use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

const CORPUS: &str = include_str!("../../../tests/oracle/vector-trie-cases.json");

fn boolean(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            match suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean layout {other}"),
            }
        })
        .unwrap()
}

#[test]
fn vector_node_clone_owns_outer_array_and_preserves_edit_and_child() {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def trie-edit (reify)) (def trie-child (reify)) (def trie-node (suss.core/pv-fresh-node trie-edit)) (suss.core/pv-aset trie-node 0 trie-child) (def trie-copy (suss.core/pv-clone-node trie-node))").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (identical? (.-edit trie-copy) trie-edit) (identical? (suss.core/pv-aget trie-copy 0) trie-child) (not (identical? (.-arr trie-node) (.-arr trie-copy))))"));
    session.eval("(suss.core/pv-aset trie-copy 0 17)").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (= (suss.core/pv-aget trie-copy 0) 17) (identical? (suss.core/pv-aget trie-node 0) trie-child))"));
}

#[test]
fn vector_trie_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            CORPUS,
            Some(include_str!("../../../tests/oracle/preludes/vector-trie.cljc")),
            &mut session,
        );
    }
}

/// Shipped core is direct-linked, so the corpus cases that redefine a trie
/// helper see no redefinition there. On core evaluated from source the
/// helpers' callers go through the vars, and every check in them is true.
#[test]
fn source_core_trie_helpers_see_redefined_helpers() {
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(deftype VectorFixture [cnt])").unwrap();
    let mut macros = suss_cli::portable_macros::CompiledMacros::new().unwrap();
    let expected = [
        ("path-live-helper-order", "[true true]"),
        ("pop-recursive-clone-order", "[true true]"),
        ("assoc-recursive-clone-order", "[true true]"),
        ("pop-collapse-does-not-clone", "true"),
    ];
    let redefining: Vec<_> = corpus["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["source"].as_str().unwrap().contains("with-redefs"))
        .collect();
    let ids: Vec<_> = redefining.iter().map(|case| case["id"].as_str().unwrap()).collect();
    assert_eq!(ids, expected.map(|(id, _)| id));
    for (case, (id, value)) in redefining.into_iter().zip(expected) {
        let units = jvm_oracle::outcome(&mut session, &mut macros, case["source"].as_str().unwrap(), false)
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        assert_eq!(String::from_utf16(&units).unwrap(), value, "{id}");
        session.collect().unwrap();
    }
}

#[test]
fn association_copies_only_selected_path_across_fragments_and_gc() {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def trie-left (suss.core/pv-fresh-node nil)) (def trie-leaf (suss.core/pv-fresh-node nil)) (suss.core/pv-aset trie-leaf 31 17) (def trie-root (suss.core/pv-fresh-node nil)) (suss.core/pv-aset trie-root 0 trie-left) (suss.core/pv-aset trie-root 1 trie-leaf) (def trie-associated (suss.core/do-assoc nil 5 trie-root 63 19))").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session, "(and (identical? (suss.core/pv-aget trie-associated 0) trie-left) (not (identical? (suss.core/pv-aget trie-associated 1) trie-leaf)) (= (suss.core/pv-aget (suss.core/pv-aget trie-associated 1) 31) 19) (= (suss.core/pv-aget trie-leaf 31) 17))"));
    session
        .eval("(suss.core/pv-aset (suss.core/pv-aget trie-associated 1) 31 23)")
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session, "(and (= (suss.core/pv-aget trie-leaf 31) 17) (= (suss.core/pv-aget (suss.core/pv-aget trie-associated 1) 31) 23))"));
}

#[test]
fn throwing_live_clone_prevents_source_parent_mutation_and_recovers() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def trie-guarded (suss.core/pv-fresh-node nil)) (suss.core/pv-aset trie-guarded 31 17) (def trie-effects 0)").unwrap();
    let Err(SessionError::Language(thrown)) = session.eval("(with-redefs [suss.core/pv-clone-node (fn [_] (do (def trie-effects (inc trie-effects)) (throw 19)))] (suss.core/do-assoc nil 0 trie-guarded 31 23))") else { panic!("expected numeric language exception") };
    session
        .inspect(&thrown, |mut store, value| {
            assert_eq!(
                suss_cli::portable_session::runtime_number(&mut store, &value)?,
                Some(suss_cli::portable_session::RuntimeNumber::Long(19))
            );
            Ok(())
        })
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (= trie-effects 1) (= (suss.core/pv-aget trie-guarded 31) 17) (= (suss.core/pv-aget (suss.core/do-assoc nil 0 trie-guarded 31 23) 31) 23) (= (suss.core/pv-aget trie-guarded 31) 17))"));
}

#[test]
fn throwing_outer_pop_clone_preserves_original_recursive_path_after_gc() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(deftype VectorFixture [cnt]) (def pop-child (suss.core/pv-fresh-node 1)) (def pop-root (suss.core/pv-fresh-node 2)) (suss.core/pv-aset pop-child 1 17) (suss.core/pv-aset pop-root 0 pop-child) (def pop-trace 0) (def pop-clone suss.core/pv-clone-node)").unwrap();
    let Err(SessionError::Language(thrown)) = session.eval("(with-redefs [suss.core/pv-clone-node (fn [n] (do (def pop-trace (+ (* pop-trace 10) (.-edit n))) (if (= (.-edit n) 2) (throw 23) (pop-clone n))))] (suss.core/pop-tail (VectorFixture. 65) 10 pop-root))") else {
        panic!("expected numeric language exception")
    };
    session
        .inspect(&thrown, |mut store, value| {
            assert_eq!(
                suss_cli::portable_session::runtime_number(&mut store, &value)?,
                Some(suss_cli::portable_session::RuntimeNumber::Long(23))
            );
            Ok(())
        })
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (= pop-trace 12) (identical? (suss.core/pv-aget pop-root 0) pop-child) (= (suss.core/pv-aget pop-child 1) 17))"));
    session
        .eval("(def pop-result (suss.core/pop-tail (VectorFixture. 65) 10 pop-root))")
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (not (identical? pop-result pop-root)) (not (identical? (suss.core/pv-aget pop-result 0) pop-child)) (nil? (suss.core/pv-aget (suss.core/pv-aget pop-result 0) 1)) (= (suss.core/pv-aget pop-child 1) 17))"));
}
