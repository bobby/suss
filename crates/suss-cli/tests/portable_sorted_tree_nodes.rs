//! Execute complete tree nodes and physical child sharing. Ported core and the
//! core-internal structural tests read other types' private fields and
//! core-private helpers, so they run as core (#278). Tests of user probe types
//! stay user code.
use suss_compile::portable_session::gc::*;
use suss_compile::portable_session::sentinel_tag;
use suss_cli::portable_session::{
    RuntimeNumber, Session, SessionError, SessionOptions, SessionValue, runtime_number,
};
use suss_compile::portable::resolve::Phase;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
fn setup(phase: Phase) -> Session {
    let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
    session.set_operation_fuel(100_000_000);
    // Ported core reads other types' private fields, so it runs as core (#278).
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.collect().unwrap();
    session
}
fn number(session: &mut Session, value: &SessionValue) -> RuntimeNumber {
    session
        .inspect(value, |store, value| Ok(runtime_number(store, &value)?.expect("Number")))
        .unwrap()
}
#[test]
fn tree_nodes_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/tree-node-cases.json"), None, &mut session);
    }
}

// Resolve source slots through the actual descriptor schema, never guessed
// source field offsets. Call only inside inspect so every reference is rooted.
macro_rules! source_field {
    ($store:ident, $value:expr, $names:expr, $wanted:expr) => {{
        let owner = $value.unwrap_anyref().unwrap().rooted_struct(&mut $store)?.unwrap();
        assert_eq!(owner.fields(&mut $store)?.count(), 4);
        let descriptor = owner
            .field(&mut $store, 0)?
            .unwrap_anyref()
            .unwrap()
            .rooted_struct(&mut $store)?
            .unwrap();
        assert_eq!(descriptor.fields(&mut $store)?.count(), 6);
        let schema = descriptor
            .field(&mut $store, 1)?
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut $store)?
            .unwrap();
        let slots = owner
            .field(&mut $store, 1)?
            .unwrap_anyref()
            .unwrap()
            .rooted_array(&mut $store)?
            .unwrap();
        assert_eq!(schema.len(&$store)?, $names.len() as u32);
        assert_eq!(slots.len(&$store)?, schema.len(&$store)?);
        let mut names = Vec::new();
        for i in 0..schema.len(&$store)? {
            let text = schema
                .get(&mut $store, i)?
                .unwrap_anyref()
                .unwrap()
                .rooted_array(&mut $store)?
                .unwrap();
            let units = text
                .elems(&mut $store)?
                .map(|v| v.unwrap_i32() as u16)
                .collect::<Vec<_>>();
            names.push(String::from_utf16(&units).unwrap());
        }
        assert_eq!(
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
            $names
        );
        slots.rooted_get(
            &mut $store,
            names.iter().position(|n| n == $wanted).unwrap() as u32,
        )?
    }};
}
const NODE_FIELDS: &[&str] = &["key", "val", "left", "right", "__hash"];

#[test]
fn nodes_preserve_canonical_classes_child_sharing_and_cache_boundaries_after_gc() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        s.eval_privileged(
            "(def native-left (BlackNode. 1 11 nil nil 41))
                (def native-right (BlackNode. 9 99 nil nil 43))
                (def native-parent (BlackNode. 6 66 native-left native-right 47))
                (def native-red-anchor (RedNode. 0 0 nil nil nil))",
        )
        .unwrap();
        let anchor = s.eval_privileged("native-parent").unwrap();
        let black_descriptor = s
            .inspect(&anchor, |mut store, value| {
                value
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap()
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .to_owned_rooted(&mut store)
            })
            .unwrap();
        let anchor = s.eval_privileged("native-red-anchor").unwrap();
        let red_descriptor = s
            .inspect(&anchor, |mut store, value| {
                value
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap()
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .to_owned_rooted(&mut store)
            })
            .unwrap();
        s.inspect(&anchor, |store, _| {
            assert!(!wasmtime::Rooted::ref_eq(
                &store,
                &black_descriptor,
                &red_descriptor
            )?);
            Ok(())
        })
        .unwrap();
        let left = s.eval_privileged("native-left").unwrap();
        let left_root = s
            .inspect(&left, |mut store, v| {
                v.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        let right = s.eval_privileged("native-right").unwrap();
        let right_root = s
            .inspect(&right, |mut store, v| {
                v.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        let original = s.eval_privileged("native-parent").unwrap();
        let original_root = s
            .inspect(&original, |mut store, v| {
                v.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        for (source, red, same, cache) in [
            ("(.blacken native-parent)", false, true, Some(47_i64)),
            ("(.redden native-parent)", true, false, None),
            (
                "(balance-left 6 66 native-left native-right)",
                false,
                false,
                None,
            ),
            (
                "(balance-right 6 66 native-left native-right)",
                false,
                false,
                None,
            ),
            (
                "(.replace native-parent 6 66 native-left native-right)",
                false,
                false,
                None,
            ),
        ] {
            let value = s.eval_privileged(source).unwrap();
            s.collect().unwrap();
            s.inspect(&value, |mut store, value| {
                let owner = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                let descriptor = owner.rooted_field(&mut store, 0)?;
                assert!(wasmtime::Rooted::ref_eq(
                    &store,
                    if red {
                        &red_descriptor
                    } else {
                        &black_descriptor
                    },
                    &descriptor.unwrap_anyref().unwrap().unwrap_rooted()
                )?);
                assert_eq!(
                    wasmtime::Rooted::ref_eq(
                        &store,
                        &original_root,
                        &value.unwrap_anyref().unwrap().unwrap_rooted()
                    )?,
                    same
                );
                for (name, root) in [("left", &left_root), ("right", &right_root)] {
                    let child = source_field!(store, value, NODE_FIELDS, name);
                    assert!(wasmtime::Rooted::ref_eq(
                        &store,
                        root,
                        &child.unwrap_anyref().unwrap().unwrap_rooted()
                    )?);
                }
                for (name, expected) in [("key", 6_i64), ("val", 66)] {
                    let field = source_field!(store, value, NODE_FIELDS, name);
                    assert_eq!(
                        runtime_number(&mut store, &field)?,
                        Some(RuntimeNumber::Long(expected))
                    );
                }
                let field = source_field!(store, value, NODE_FIELDS, "__hash");
                match cache {
                    None => assert_eq!(
                        sentinel_tag(&mut store, &field)?.unwrap(),
                        0
                    ),
                    Some(n) => assert_eq!(
                        runtime_number(&mut store, &field)?,
                        Some(RuntimeNumber::Long(n))
                    ),
                }
                Ok(())
            })
            .unwrap();
        }
        s.eval_privileged(
            "(def native-insertion (RedNode. 4 44
                  (RedNode. 2 22 native-left native-right 53) native-right 59))",
        )
        .unwrap();
        let rotated = s
            .eval_privileged("(balance-left 6 66 native-insertion native-right)")
            .unwrap();
        s.collect().unwrap();
        s.inspect(&rotated, |mut store, value| {
            let owner = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
            let owner_descriptor = owner
                .rooted_field(&mut store, 0)?
                .unwrap_anyref()
                .unwrap()
                .to_owned_rooted(&mut store)?;
            assert!(wasmtime::Rooted::ref_eq(
                &store,
                &red_descriptor,
                &owner_descriptor
            )?);
            let left_node = source_field!(store, value, NODE_FIELDS, "left");
            let right_node = source_field!(store, value, NODE_FIELDS, "right");
            for child in [&left_node, &right_node] {
                let object = child.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                let object_descriptor = object
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .to_owned_rooted(&mut store)?;
                assert!(wasmtime::Rooted::ref_eq(
                    &store,
                    &black_descriptor,
                    &object_descriptor
                )?);
                let cache = source_field!(store, child, NODE_FIELDS, "__hash");
                assert_eq!(
                    sentinel_tag(&mut store, &cache)?.unwrap(),
                    0
                );
            }
            for (child, slot, root) in [
                (&left_node, "left", &left_root),
                (&left_node, "right", &right_root),
                (&right_node, "left", &right_root),
                (&right_node, "right", &right_root),
            ] {
                let shared = source_field!(store, child, NODE_FIELDS, slot);
                assert!(wasmtime::Rooted::ref_eq(
                    &store,
                    root,
                    &shared.unwrap_anyref().unwrap().unwrap_rooted()
                )?);
            }
            Ok(())
        })
        .unwrap();
        for (source, n) in [
            ("(.-__hash native-left)", 41_i64),
            ("(.-__hash native-right)", 43),
            ("(.-__hash native-parent)", 47),
            ("(.-__hash native-insertion)", 59),
            ("(.-__hash (.-left native-insertion))", 53),
        ] {
            let value = s.eval_privileged(source).unwrap();
            s.collect().unwrap();
            assert_eq!(number(&mut s, &value), RuntimeNumber::Long(n));
        }
    }
}

#[test]
fn tree_reduction_preserves_wrapper_identity_original_throw_and_effect_order() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        s.eval_privileged("(def tree-effects 0) (def tree-stop (reduced false))
                (def native-tree (BlackNode. 2 20 (BlackNode. 1 10 nil nil nil) (BlackNode. 3 30 nil nil nil) nil))").unwrap();
        let stop = s.eval_privileged("tree-stop").unwrap();
        let stop_root = s
            .inspect(&stop, |mut store, v| {
                v.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        let value = s
            .eval_privileged(
                "(tree-map-kv-reduce native-tree
                (fn [acc k v] (def tree-effects (+ (* tree-effects 10) k))
                   (if (= k 2) tree-stop acc)) 0)",
            )
            .unwrap();
        s.collect().unwrap();
        s.inspect(&value, |mut store, value| {
            assert!(wasmtime::Rooted::ref_eq(
                &store,
                &stop_root,
                &value.unwrap_anyref().unwrap().unwrap_rooted()
            )?);
            let inner = source_field!(store, value, &["val"], "val");
            assert_eq!(
                sentinel_tag(&mut store, &inner)?.unwrap(),
                2
            );
            Ok(())
        })
        .unwrap();
        let effects = s.eval_privileged("tree-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(12));
        s.eval_privileged("(def tree-effects 0)").unwrap();
        let Err(SessionError::Language(payload)) = s.eval_privileged(
            "(tree-map-kv-reduce native-tree
            (fn [acc k v] (def tree-effects (+ (* tree-effects 10) k)) (throw 73)) 0)",
        ) else {
            panic!("original payload")
        };
        s.collect().unwrap();
        assert_eq!(number(&mut s, &payload), RuntimeNumber::Long(73));
        let effects = s.eval_privileged("tree-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(1));
        let recovered = s
            .eval_privileged("(tree-map-kv-reduce native-tree (fn [acc k v] (+ acc v)) 0)")
            .unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &recovered), RuntimeNumber::Long(60));
    }
}

#[test]
fn hyphenated_object_methods_preserve_receiver_lookup_and_argument_order() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        s.eval(
            "(def method-effects 0)
            (deftype TreeMethodProbe [x] Object
              (read-value [this] x)
              (read-value [this y] (+ x y)))",
        )
        .unwrap();
        let result = s
            .eval(
                "(.read-value (do (def method-effects 1) (TreeMethodProbe. 7))
                (do (def method-effects (+ (* method-effects 10) 2)) 9))",
            )
            .unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &result), RuntimeNumber::Long(16));
        let effects = s.eval("method-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(12));
        let result = s.eval("(.read-value (TreeMethodProbe. 7))").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &result), RuntimeNumber::Long(7));
        // ClojureScript munges the source property spelling consistently; an
        // absent field reads nil rather than becoming a compile-time error.
        let missing = s
            .eval("(nil? (.-bad-name (TreeMethodProbe. 7)))")
            .unwrap();
        assert_eq!(
            s.inspect(&missing, |mut store, value| {
                Ok(sentinel_tag(&mut store, &value)?.unwrap())
            })
            .unwrap(),
            4
        );
        s.eval("(def method-effects 0)").unwrap();
        let Err(SessionError::Language(payload)) = s.eval(
            "(.read-value
            (do (def method-effects 1) (throw 73))
            (do (def method-effects 2) 9))",
        ) else {
            panic!("owner throw")
        };
        s.collect().unwrap();
        assert_eq!(number(&mut s, &payload), RuntimeNumber::Long(73));
        let effects = s.eval("method-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(1));
    }
}

#[test]
fn this_as_restores_the_enclosing_receiver_after_nested_calls_and_language_throws() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        s.eval(
            "(deftype ThisReceiverProbe [tag] Object
               (is-self [this] (this-as receiver (identical? receiver this)))
               (nested [this other]
                 (let [inner (.is-self other)]
                   (and inner (this-as receiver (identical? receiver this)))))
               (throws [this] (throw 73))
               (catches-inner [this other]
                 (try (.throws other)
                   (catch :default error
                     (this-as receiver (identical? receiver this))))))",
        )
        .unwrap();
        for expression in [
            "(.is-self (ThisReceiverProbe. 1))",
            "(.nested (ThisReceiverProbe. 1) (ThisReceiverProbe. 2))",
            "(.catches-inner (ThisReceiverProbe. 1) (ThisReceiverProbe. 2))",
        ] {
            let result = s
                .eval(&format!("(if {expression} 1 0)"))
                .unwrap();
            s.collect().unwrap();
            assert_eq!(number(&mut s, &result), RuntimeNumber::Long(1), "{expression}");
        }
    }
}

#[test]
fn direct_nominal_protocol_call_captures_live_method_before_argument_effects() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        s.eval(
            "(def direct-effects 0)
             (deftype TreeIndexedProbe [x])
             (extend-type TreeIndexedProbe IIndexed
               (-nth ([this n] (.-x this)) ([this n not-found] not-found)))",
        )
        .unwrap();
        let value = s
            .eval(
                "(suss.bootstrap/direct-protocol-call IIndexed -nth
                (do (def direct-effects 1) (TreeIndexedProbe. 7))
                (do (def direct-effects (+ (* direct-effects 10) 2))
                    (extend-type TreeIndexedProbe IIndexed
                      (-nth [this n] 9)
                      (-nth [this n not-found] not-found)) 0))",
            )
            .unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &value), RuntimeNumber::Long(7));
        let effects = s.eval("direct-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(12));
        let value = s
            .eval("(suss.bootstrap/direct-protocol-call IIndexed -nth (TreeIndexedProbe. 7) 0)")
            .unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &value), RuntimeNumber::Long(9));
        for source in [
            "(suss.bootstrap/direct-protocol-call IIndexed unknown (TreeIndexedProbe. 7) 0)",
            "(suss.bootstrap/direct-protocol-call IIndexed -nth)",
            "(suss.bootstrap/direct-protocol-call IIndexed -nth (TreeIndexedProbe. 7))",
            "(suss.bootstrap/direct-protocol-call IIndexed -nth (TreeIndexedProbe. 7) 0 nil nil)",
            "(suss.bootstrap/direct-protocol-call NotAProtocol -nth (TreeIndexedProbe. 7) 0)",
            "(suss.bootstrap/direct-protocol-call cljs.core/IIndexed -nth (TreeIndexedProbe. 7) 0)",
        ] {
            assert!(s.eval(source).is_err(), "{source}");
        }
        s.eval("(def direct-effects 0)").unwrap();
        let Err(SessionError::Language(payload)) = s.eval(
            "(suss.bootstrap/direct-protocol-call IIndexed -nth
            (do (def direct-effects 1) (throw 73))
            (do (def direct-effects 2) 0))",
        ) else {
            panic!("owner throw")
        };
        s.collect().unwrap();
        assert_eq!(number(&mut s, &payload), RuntimeNumber::Long(73));
        let effects = s.eval("direct-effects").unwrap();
        s.collect().unwrap();
        assert_eq!(number(&mut s, &effects), RuntimeNumber::Long(1));
    }
}
