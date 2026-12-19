#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::{RuntimeNumber, Session, SessionValue};

fn number(session: &mut Session, value: &SessionValue) -> RuntimeNumber {
    session
        .inspect(value, |store, value| {
            Ok(suss_cli::portable_session::runtime_number(store, &value)?.expect("Number layout"))
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> RuntimeNumber {
    let value = session.eval(source).unwrap();
    number(session, &value)
}
fn session() -> Session {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
}

#[test]
fn source_apply_preserves_fixed_variadic_and_captured_functions_after_gc() {
    let mut session = session();
    session.eval("(def original (fn [x y] (+ x y))) (def captured original) (def variadic (fn [x & xs] (+ x (count xs))))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(apply captured [17 19])"),
        RuntimeNumber::Long(36)
    );
    assert_eq!(
        eval_number(&mut session, "(apply variadic 10 [1 2 3])"),
        RuntimeNumber::Long(13)
    );
    session.eval("(def original (fn [x y] 99))").unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(apply captured 20 [22])"),
        RuntimeNumber::Long(42)
    );
}

#[test]
fn source_apply_invokes_actual_metafn_and_collection_methods() {
    let mut session = session();
    session
        .eval("(def wrapped (with-meta (fn [x] (+ x 1)) {:doc 7}))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(apply wrapped [41])"),
        RuntimeNumber::Long(42)
    );
    assert_eq!(
        eval_number(&mut session, "(apply [17 19] [1])"),
        RuntimeNumber::Long(19)
    );
    assert_eq!(
        eval_number(&mut session, "(apply {:x 23} [:x])"),
        RuntimeNumber::Long(23)
    );
    assert_eq!(
        eval_number(&mut session, "(apply :x [{:x 29}])"),
        RuntimeNumber::Long(29)
    );
}

#[test]
fn source_apply_runs_operands_once_before_language_arity_failure() {
    let mut session = session();
    session
        .eval("(def effects 0) (def target (fn [x] x))")
        .unwrap();
    assert!(matches!(session.eval("(apply (do (def effects 1) target) (do (def effects (+ effects 10)) 7) (do (def effects (+ effects 100)) [8]))"), Err(suss_cli::portable_session::SessionError::Language(_))));
    assert_eq!(eval_number(&mut session, "effects"), RuntimeNumber::Long(111));
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(apply target [42])"),
        RuntimeNumber::Long(42)
    );
}

#[test]
fn source_apply_high_arity_and_sequence_tail_are_preserved() {
    let mut session = session();
    let parameters = (0..25)
        .map(|i| format!("a{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let arguments = (0..25).map(|i| i.to_string()).collect::<Vec<_>>().join(" ");
    assert_eq!(
        eval_number(
            &mut session,
            &format!("(apply (fn [{parameters}] a24) [{arguments}])")
        ),
        RuntimeNumber::Long(24)
    );
    session.eval("(def seq-effects 0) (deftype ApplySeq [n] ISeqable (-seq [this] this) ISeq (-first [_] (do (def seq-effects (+ seq-effects 10)) n)) (-rest [_] (do (def seq-effects (+ seq-effects 100)) (ApplySeq. (+ n 1)))) INext (-next [_] (do (def seq-effects (+ seq-effects 1)) (ApplySeq. (+ n 1)))))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(apply (fn [x y & more] x) (ApplySeq. 0))"),
        RuntimeNumber::Long(0)
    );
    // JVM 1.12.6's next-only preflight/extraction: three next calls,
    // two first calls and two extraction next calls (3 + 20 + 2).
    // Primary probe: target/probe/pr474-weighted-next-jvm.log.
    assert_eq!(eval_number(&mut session, "seq-effects"), RuntimeNumber::Long(25));
    session.collect().unwrap();
    assert_eq!(
        eval_number(
            &mut session,
            "(apply (fn [& more] (first more)) (ApplySeq. 99))"
        ),
        RuntimeNumber::Long(99)
    );
}

/// `apply` behaves as JVM Clojure's in both phases (#597), including strict
/// fixed and vector arity.
#[test]
fn source_apply_corpus_matches_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let _bridge = suss_cli::portable_macro_data::FormBridge::new(&mut session).unwrap();
        session.enter_namespace("user").unwrap();
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/source-apply-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/source-apply.cljc")),
            &mut session,
        );
    }
}
