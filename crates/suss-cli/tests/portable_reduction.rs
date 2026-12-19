use suss_cli::portable_session::{RuntimeNumber, Session, SessionValue};

#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn number(session: &mut Session, value: &SessionValue) -> RuntimeNumber {
    session
        .inspect(value, |store, value| {
            Ok(suss_cli::portable_session::runtime_number(store, &value)?.expect("Number layout"))
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> RuntimeNumber {
    let value = session.eval(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    number(session, &value)
}

fn eval_bool(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    boolean(session, &value)
}
fn boolean(session: &mut Session, value: &SessionValue) -> bool {
    session
        .inspect(value, |mut store, value| {
            match suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean {other}"),
            }
        })
        .unwrap()
}

#[test]
fn reduction_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/reduction-cases.json"), None, &mut session);
    }
}

#[test]
fn reduced_values_and_saved_reducers_survive_gc_and_language_errors() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def retained-reduced (reduced (list 17 19))) (def retained-reducer reduce) (def reduction-error-trace 0)").unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(
            &mut session,
            "(retained-reducer + (deref retained-reduced))"
        ),
        RuntimeNumber::Long(36)
    );
    for source in [
        "(reduce)",
        "(reduce +)",
        "(array-reduce (array 1) + 0 0 (do (def reduction-error-trace 17) nil))",
        "(reduce (fn [a] a) 0 (list 1 2))",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        session.collect().unwrap();
        assert_eq!(
            eval_number(
                &mut session,
                "(retained-reducer + (deref retained-reduced))"
            ),
            RuntimeNumber::Long(36)
        );
    }
    assert_eq!(
        eval_number(&mut session, "reduction-error-trace"),
        RuntimeNumber::Long(17)
    );
    let Err(SessionError::Language(value)) = session.eval("(reduce (fn [a b] (def reduction-error-trace (+ (* reduction-error-trace 10) b)) (throw 73)) 0 (list 1 2 3))") else { panic!("typed reducer exception"); };
    session.collect().unwrap();
    assert_eq!(number(&mut session, &value), RuntimeNumber::Long(73));
    assert_eq!(
        eval_number(&mut session, "reduction-error-trace"),
        RuntimeNumber::Long(171)
    );
    assert!(eval_bool(&mut session, "(reduced? retained-reduced)"));
    assert_eq!(
        eval_number(
            &mut session,
            "(retained-reducer + (deref retained-reduced))"
        ),
        RuntimeNumber::Long(36)
    );
}

/// Reduced stops reduce and reduce-kv at the 32-item chunk boundary as in
/// JVM Clojure, in both phases (#597).
#[test]
fn reduced_stops_vector_callbacks_at_chunk_boundaries_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/reduction-boundary-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/reduction-boundary.cljc")),
            &mut session,
        );
    }
}
