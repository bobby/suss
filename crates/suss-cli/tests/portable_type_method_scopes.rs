use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn type_method_scopes_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/type-method-scope-cases.json"),
            None,
            &mut session,
        );
    }
}

#[test]
fn unresolved_type_method_capture_is_compile_atomic_and_session_recovers() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(def scope-factor 11) (def scope-kept 17) (defprotocol ScopeTransaction (scope-transaction [this]))").unwrap();
    let source = "(do (def scope-unpublished 19) (let [scope-private 7] (deftype ScopeInvalid [] ScopeTransaction (scope-transaction [this] scope-private))))";
    let error = session.eval(source).unwrap_err();
    let SessionError::Compile(diagnostic) = error else {
        panic!("Expected a located compile error");
    };
    assert_eq!(&source[diagnostic.span], "scope-private");
    assert!(diagnostic
        .message
        .contains("Unresolved Runtime name scope-private"));
    for symbol in ["scope-unpublished", "ScopeInvalid", "->ScopeInvalid"] {
        assert!(
            matches!(session.eval(symbol), Err(SessionError::Compile(_))),
            "{symbol}"
        );
    }
    session.collect().unwrap();
    let result = session.eval("(let [scope-factor 7] (do (deftype ScopeRecovery [value] ScopeTransaction (scope-transaction [this] (* value scope-factor))) (+ scope-kept scope-factor (scope-transaction (ScopeRecovery. 5)))))").unwrap();
    session.collect().unwrap();
    session
        .inspect(&result, |store, value| {
            assert_eq!(
                suss_cli::portable_session::runtime_number(store, &value)?,
                Some(suss_cli::portable_session::RuntimeNumber::Long(79))
            );
            Ok(())
        })
        .unwrap();
}
