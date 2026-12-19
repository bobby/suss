use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn eval_bool(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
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
fn default_hash_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/default-hash-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/default-hash.cljc")),
            &mut session,
        );
    }
}

#[test]
fn default_hash_errors_preserve_effects_and_private_adapter_is_checked() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def default-effect false) (def default-survivor (fn [] 17))")
        .unwrap();
    for source in ["nil", "false", "17", "\"text\""] {
        assert!(
            matches!(
                session.eval(&format!("(-hash (do (def default-effect true) {source}))")),
                Err(SessionError::Language(_))
            ),
            "{source}"
        );
        session.collect().unwrap();
        assert!(eval_bool(&mut session, "default-effect"));
        assert!(eval_bool(
            &mut session,
            "(= (-hash default-survivor) (suss.bootstrap/identity-uid default-survivor))"
        ));
    }
    for source in [
        "(suss.bootstrap/object-default-prototype)",
        "(suss.bootstrap/object-default-prototype nil)",
        "suss.bootstrap/object-default-prototype",
    ] {
        let Err(SessionError::Compile(error)) =
            session.eval(&format!("(def default-ghost 7) {source}"))
        else {
            panic!("private prototype adapter must fail before publication");
        };
        assert!(error.span.end > error.span.start);
        assert!(matches!(
            session.eval("default-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
}

#[test]
fn captured_default_dispatch_preserves_identity_across_gc() {
    let mut session = Session::new_repl().unwrap();
    session.eval("(def review-hash -hash) (def review-owner (reify)) (def review-owner-id (review-hash review-owner))").unwrap();
    session.collect().unwrap();
    assert!(eval_bool(&mut session, "(= (review-hash review-owner) review-owner-id)"));
}
