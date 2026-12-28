//! Execute retained sorted collections and independently decode their contracts.
use suss_compile::portable_session::gc::*;
use suss_test_support::portable_decode;
use portable_decode::{Decoder, Observation};
use serde_json::{Value, json};
use suss_cli::portable_session::{Session, SessionError, SessionOptions, SessionValue};
use suss_compile::portable::resolve::Phase;
use wasmtime::{AnyRef, OwnedRooted, Val};
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/sorted-tree.cljc");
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
    session.eval("(def sorted-effects 0)").unwrap();
    session
}
fn value_json(value: Observation) -> Value {
    match value {
        Observation::Nil => json!({"tag":"nil"}),
        Observation::Bool(value) => json!({"tag":"bool","value":value}),
        Observation::Number(bits) => json!({"tag":"number","bits":format!("{bits:016x}")}),
        Observation::Long(value) => json!({"tag":"long","value":value.to_string()}),
        Observation::String(units) => json!({"tag":"string","units":units}),
        Observation::Vector(items) => {
            json!({"tag":"vector","items":items.into_iter().map(value_json).collect::<Vec<_>>()})
        }
        other => panic!("Unexpected closed observation: {other:?}"),
    }
}
#[test]
fn sorted_collections_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/sorted-tree-cases.json"), Some(PRELUDE), &mut session);
    }
}

// Resolve each nested source field from the actual descriptor schema.
fn field(
    session: &mut Session,
    anchor: &SessionValue,
    path: &[(&[&str], &str)],
) -> OwnedRooted<AnyRef> {
    nullable_field(session, anchor, path).expect("non-nil field")
}
// ABI v3 nil is a null reference, so a nil field has no rooted reference.
fn nullable_field(
    session: &mut Session,
    anchor: &SessionValue,
    path: &[(&[&str], &str)],
) -> Option<OwnedRooted<AnyRef>> {
    session
        .inspect(anchor, |mut store, mut value| {
            for (names, wanted) in path {
                let owner = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                assert_eq!(owner.fields(&mut store)?.count(), 4);
                let descriptor = owner
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap();
                assert_eq!(descriptor.fields(&mut store)?.count(), 6);
                let schema = descriptor
                    .rooted_field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                assert_eq!(schema.len(&store)?, names.len() as u32);
                let slots = owner
                    .rooted_field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                assert_eq!(slots.len(&store)?, names.len() as u32);
                let mut observed = Vec::new();
                for index in 0..schema.len(&store)? {
                    let name = schema
                        .rooted_get(&mut store, index)?
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_array(&mut store)?
                        .unwrap();
                    assert!(name.len(&store)? <= 32);
                    assert!(matches!(
                        name.ty(&store)?.element_type(),
                        wasmtime::StorageType::I16
                    ));
                    let units = name
                        .elems(&mut store)?
                        .map(|v| v.unwrap_i32() as u16)
                        .collect::<Vec<_>>();
                    observed.push(String::from_utf16(&units).unwrap());
                }
                assert_eq!(
                    observed.iter().map(String::as_str).collect::<Vec<_>>(),
                    *names
                );
                value = slots.get(
                    &mut store,
                    names.iter().position(|n| *n == *wanted).unwrap() as u32,
                )?;
            }
            Ok(match value.unwrap_anyref() {
                Some(reference) => Some(reference.to_owned_rooted(&mut store)?),
                None => None,
            })
        })
        .unwrap()
}
fn same(
    session: &mut Session,
    anchor: &SessionValue,
    a: &OwnedRooted<AnyRef>,
    b: &OwnedRooted<AnyRef>,
) -> bool {
    session
        .inspect(anchor, |store, _| wasmtime::Rooted::ref_eq(&store, a, b))
        .unwrap()
}
const MAP_FIELDS: &[&str] = &["comp", "tree", "cnt", "meta", "__hash"];
const NODE_FIELDS: &[&str] = &["key", "val", "left", "right", "__hash"];
#[test]
fn tree_map_update_sharing_comparator_identity_and_old_tree_survive_gc() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut s = setup(phase);
        let original = s
            .eval("(def sorted-old (sorted-map 2 20 1 10 3 30)) sorted-old")
            .unwrap();
        let comp_root = field(&mut s, &original, &[(MAP_FIELDS, "comp")]);
        let tree_root = field(&mut s, &original, &[(MAP_FIELDS, "tree")]);
        let left_root = field(
            &mut s,
            &original,
            &[(MAP_FIELDS, "tree"), (NODE_FIELDS, "left")],
        );
        let updated = s.eval("(assoc sorted-old 4 40)").unwrap();
        s.collect().unwrap();
        let next_tree = field(&mut s, &updated, &[(MAP_FIELDS, "tree")]);
        assert!(!same(&mut s, &updated, &next_tree, &tree_root));
        let next_left = field(
            &mut s,
            &updated,
            &[(MAP_FIELDS, "tree"), (NODE_FIELDS, "left")],
        );
        assert!(!same(&mut s, &updated, &next_left, &left_root));
        let nested_left = field(
            &mut s,
            &updated,
            &[
                (MAP_FIELDS, "tree"),
                (NODE_FIELDS, "left"),
                (NODE_FIELDS, "left"),
            ],
        );
        assert!(same(&mut s, &updated, &nested_left, &left_root));
        let reference: Value=serde_json::from_str(include_str!("../../../tests/oracle/fixtures/sorted-tree-sharing.json")).unwrap();
        let mut classes = Vec::new();
        for (name, source) in [
            ("BlackNode", "(BlackNode. 0 0 nil nil nil)"),
            ("RedNode", "(RedNode. 0 0 nil nil nil)"),
        ] {
            let anchor = s.eval_privileged(source).unwrap();
            let (descriptor, ty) = s
                .inspect(&anchor, |mut store, value| {
                    let owner = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                    Ok((
                        owner
                            .rooted_field(&mut store, 0)?
                            .unwrap_anyref()
                            .unwrap()
                            .to_owned_rooted(&mut store)?,
                        owner.ty(&store)?,
                    ))
                })
                .unwrap();
            classes.push((anchor, descriptor, ty, name));
        }
        s.collect().unwrap();
        assert_rotation_shape(
            &mut s,
            &original,
            &[(MAP_FIELDS, "tree")],
            &reference["old"],
            &classes,
            &mut Vec::new(),
        );
        assert_rotation_shape(
            &mut s,
            &updated,
            &[(MAP_FIELDS, "tree")],
            &reference["updated"],
            &classes,
            &mut Vec::new(),
        );
        let next_comp = field(&mut s, &updated, &[(MAP_FIELDS, "comp")]);
        assert!(same(&mut s, &updated, &next_comp, &comp_root));
        let old_root = s
            .inspect(&original, |mut store, value| {
                value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        for source in ["(assoc sorted-old 2 20)", "(dissoc sorted-old 99)"] {
            let unchanged = s.eval(source).unwrap();
            s.collect().unwrap();
            let new_root = s
                .inspect(&unchanged, |mut store, value| {
                    value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
                })
                .unwrap();
            assert!(same(&mut s, &unchanged, &new_root, &old_root));
        }
        let cnt = field(&mut s, &original, &[(MAP_FIELDS, "cnt")]);
        s.inspect(&original, |mut store, _| {
            let rooted = cnt.to_rooted(&mut store);
            assert_eq!(
                suss_cli::portable_session::runtime_number(&mut store, &Val::from(rooted))?,
                Some(suss_cli::portable_session::RuntimeNumber::Long(3)),
                "raw count long"
            );
            Ok(())
        })
        .unwrap();
        let cmp_throw =
            s.eval("(sorted-map-by (fn [a b] (def sorted-effects 1) (throw 73)) 1 10 2 20)");
        let Err(SessionError::Language(payload)) = cmp_throw else {
            panic!("original comparator throw")
        };
        s.collect().unwrap();
        let mut decoder = Decoder::capture(&mut s, 128).unwrap();
        assert_eq!(
            value_json(decoder.decode_session(&mut s, &payload).unwrap()),
            json!({"tag":"long","value":"73"})
        );
        let trace = s.eval("sorted-effects").unwrap();
        let mut decoder = Decoder::capture(&mut s, 128).unwrap();
        assert_eq!(
            value_json(decoder.decode_session(&mut s, &trace).unwrap()),
            json!({"tag":"long","value":"1"})
        );
    }
}

#[test]
fn additional_typed_protocol_pairs_ignore_public_rebinding_and_retain_capture_order() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = setup(phase);
        session
            .eval(
                "(deftype SortedDispatchProbe [x]
            IEquiv (-equiv [this other] x)
            IAssociative (-assoc [this k v] x) (-contains-key? [this k] true)
            ISeq (-first [this] x) (-rest [this] nil)
            INext (-next [this] nil)
            IMapEntry (-key [this] x) (-val [this] x))
          (extend-type SortedDispatchProbe ILookup
            (-lookup ([this k] (.-x this)) ([this k not-found] not-found)))",
            )
            .unwrap();
        for (protocol, method, args, expected) in [
            (
                "IEquiv",
                "-equiv",
                "nil",
                json!({"tag":"long","value":"7"}),
            ),
            (
                "ILookup",
                "-lookup",
                "0",
                json!({"tag":"long","value":"7"}),
            ),
            (
                "ILookup",
                "-lookup",
                "0 17",
                json!({"tag":"long","value":"17"}),
            ),
            (
                "IAssociative",
                "-assoc",
                "0 17",
                json!({"tag":"long","value":"7"}),
            ),
            (
                "ISeq",
                "-first",
                "",
                json!({"tag":"long","value":"7"}),
            ),
            ("INext", "-next", "", json!({"tag":"nil"})),
            (
                "IMapEntry",
                "-val",
                "",
                json!({"tag":"long","value":"7"}),
            ),
        ] {
            let source = format!(
                "(with-redefs [{method} (fn [& xs] (throw 73))] (suss.bootstrap/direct-protocol-call {protocol} {method} (SortedDispatchProbe. 7) {args}))"
            );
            let result = session.eval(&source).unwrap();
            session.collect().unwrap();
            let mut decoder = Decoder::capture(&mut session, 128).unwrap();
            assert_eq!(
                value_json(decoder.decode_session(&mut session, &result).unwrap()),
                expected
            );
        }
        let value = session
            .eval(
                "(suss.bootstrap/direct-protocol-call ILookup -lookup
            (do (def sorted-effects 1) (SortedDispatchProbe. 7))
            (do (def sorted-effects (+ (* sorted-effects 10) 2))
                (extend-type SortedDispatchProbe ILookup
                    (-lookup [this k] 9) (-lookup [this k not-found] not-found)) 0))",
            )
            .unwrap();
        session.collect().unwrap();
        let mut decoder = Decoder::capture(&mut session, 128).unwrap();
        assert_eq!(
            value_json(decoder.decode_session(&mut session, &value).unwrap()),
            json!({"tag":"long","value":"7"})
        );
        let trace = session.eval("sorted-effects").unwrap();
        let mut decoder = Decoder::capture(&mut session, 128).unwrap();
        assert_eq!(
            value_json(decoder.decode_session(&mut session, &trace).unwrap()),
            json!({"tag":"long","value":"12"})
        );
        let value = session
            .eval(
                "(suss.bootstrap/direct-protocol-call ILookup -lookup (SortedDispatchProbe. 7) 0)",
            )
            .unwrap();
        let mut decoder = Decoder::capture(&mut session, 128).unwrap();
        assert_eq!(
            value_json(decoder.decode_session(&mut session, &value).unwrap()),
            json!({"tag":"long","value":"9"})
        );
        for source in [
            "(suss.bootstrap/direct-protocol-call ILookup -lookup (SortedDispatchProbe. 7))",
            "(suss.bootstrap/direct-protocol-call ILookup -lookup (SortedDispatchProbe. 7) 0 nil nil)",
            "(suss.bootstrap/direct-protocol-call ISeq -first (SortedDispatchProbe. 7) 0)",
            "(suss.bootstrap/direct-protocol-call ISeq -rest (SortedDispatchProbe. 7))",
            "(suss.bootstrap/direct-protocol-call cljs.core/ILookup -lookup (SortedDispatchProbe. 7) 0)",
        ] {
            assert!(session.eval(source).is_err(), "{source}");
        }
    }
}

// Independently compare every actual canonical node, source field and exact
// numeric bits with the freshly observed old/new rotation trees.
fn assert_rotation_shape(
    session: &mut Session,
    anchor: &SessionValue,
    path: &[(&[&str], &str)],
    expected: &Value,
    classes: &[(
        SessionValue,
        OwnedRooted<AnyRef>,
        wasmtime::StructType,
        &str,
    )],
    ancestors: &mut Vec<OwnedRooted<AnyRef>>,
) {
    assert!(ancestors.len() < 64);
    let actual = nullable_field(session, anchor, path);
    if expected.is_null() {
        assert!(actual.is_none(), "nil tree child");
        return;
    }
    let actual = actual.expect("non-nil tree child");
    session
        .inspect(anchor, |mut store, _| {
            let rooted = actual.to_rooted(&mut store);
            for parent in ancestors.iter() {
                assert!(
                    !wasmtime::Rooted::ref_eq(&store, parent, &actual)?,
                    "tree cycle"
                );
            }
            let owner = rooted.rooted_struct(&mut store)?.expect("node storage");
            assert_eq!(owner.fields(&mut store)?.count(), 4);
            let descriptor = owner.rooted_field(&mut store, 0)?;
            let descriptor = descriptor.unwrap_anyref().unwrap();
            let class = classes
                .iter()
                .find_map(|(_, known, ty, name)| {
                    if wasmtime::Rooted::ref_eq(&store, known, &descriptor.unwrap_rooted()).unwrap() {
                        Some((ty, *name))
                    } else {
                        None
                    }
                })
                .expect("canonical node class");
            assert!(wasmtime::StructType::eq(&owner.ty(&store)?, class.0));
            assert_eq!(class.1, expected["class"].as_str().unwrap());
            Ok(())
        })
        .unwrap();
    ancestors.push(actual);
    for name in ["key", "val"] {
        let mut child_path = path.to_vec();
        child_path.push((NODE_FIELDS, name));
        let value = field(session, anchor, &child_path);
        session
            .inspect(anchor, |mut store, _| {
                let rooted = value.to_rooted(&mut store);
                assert_eq!(
                    suss_cli::portable_session::runtime_number(&mut store, &Val::from(rooted))?,
                    Some(suss_cli::portable_session::RuntimeNumber::Long(
                        expected[name].as_i64().unwrap()
                    )),
                    "raw long {name}"
                );
                Ok(())
            })
            .unwrap();
    }
    let mut hash_path = path.to_vec();
    hash_path.push((NODE_FIELDS, "__hash"));
    let hash = nullable_field(session, anchor, &hash_path);
    assert!(expected["hash"].is_null());
    assert!(hash.is_none(), "nil hash");
    for name in ["left", "right"] {
        let mut child_path = path.to_vec();
        child_path.push((NODE_FIELDS, name));
        assert_rotation_shape(
            session,
            anchor,
            &child_path,
            &expected[name],
            classes,
            ancestors,
        );
    }
    ancestors.pop();
}
