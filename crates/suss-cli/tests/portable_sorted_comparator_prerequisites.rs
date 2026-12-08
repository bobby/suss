//! Sorted comparator prerequisites: identifier comparison and ci-reduce.
use suss_cli::portable_session::{RuntimeNumber, Session, SessionError, SessionOptions, SessionValue};
use suss_compile::portable::resolve::Phase;
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/sorted-prerequisite.cljc");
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
        .inspect(value, |store, value| {
            Ok(suss_cli::portable_session::runtime_number(store, &value)?.expect("Number"))
        })
        .unwrap()
}
/// A number's kind and exact bits, so -0.0 differs from 0.0.
fn exact(number: RuntimeNumber) -> (bool, u64) {
    match number {
        RuntimeNumber::Long(value) => (true, value as u64),
        RuntimeNumber::Double(value) => (false, value.to_bits()),
    }
}
#[test]
fn sorted_prerequisites_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/sorted-prerequisite-cases.json"), Some(PRELUDE), &mut session);
    }
}
#[test]
fn sorted_prerequisite_returns_and_original_throw_payload_are_independently_decoded() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = setup(phase);
        for (source, expected) in [
            (
                "(ci-reduce [-0.0] (fn [_ _] (throw 73)))",
                RuntimeNumber::Double(-0.0),
            ),
            ("(ci-reduce [] (fn [] 17))", RuntimeNumber::Long(17)),
            (
                "(ci-reduce [1 2] (fn [_ _] (reduced -0.0)))",
                RuntimeNumber::Double(-0.0),
            ),
            (
                "(ci-reduce [1] (fn [_ _] (reduced ##Inf)) 0)",
                RuntimeNumber::Double(f64::INFINITY),
            ),
            (
                "(compare-symbols (symbol \"n\" \"a\") (symbol \"n\" \"b\"))",
                RuntimeNumber::Long(-1),
            ),
            (
                "(compare-keywords (keyword \"n\" \"b\") (keyword \"n\" \"a\"))",
                RuntimeNumber::Long(1),
            ),
        ] {
            let value = session.eval(source).unwrap();
            session.collect().unwrap();
            assert_eq!(exact(number(&mut session, &value)), exact(expected), "{source}");
        }
        let value = session
            .eval("(ci-reduce [1] (fn [_ _] (reduced ##NaN)) 0)")
            .unwrap();
        session.collect().unwrap();
        assert!(matches!(number(&mut session, &value), RuntimeNumber::Double(value) if value.is_nan()));
        session.eval("(def sorted-effect 0)").unwrap();
        let Err(SessionError::Language(payload)) = session.eval(
            "(ci-reduce [1 2] (fn [_ _] (set! sorted-effect (+ sorted-effect 1)) (throw 73)) 0)",
        ) else {
            panic!("original reducer throw required")
        };
        session.collect().unwrap();
        assert_eq!(number(&mut session, &payload), RuntimeNumber::Long(73));
        let trace = session.eval("sorted-effect").unwrap();
        session.collect().unwrap();
        assert_eq!(number(&mut session, &trace), RuntimeNumber::Long(1));
        let recovery = session.eval("(ci-reduce [17 23] + 0)").unwrap();
        session.collect().unwrap();
        assert_eq!(number(&mut session, &recovery), RuntimeNumber::Long(40));
    }
}
