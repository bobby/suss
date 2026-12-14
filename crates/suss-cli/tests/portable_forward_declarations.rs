use suss_cli::portable_session::Session;
use suss_compile::portable_session::sentinel_tag;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn forward_declarations_match_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/forward-declaration-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/forward-declaration.cljc")),
            &mut session,
        );
    }
}

#[test]
fn declaration_errors_are_atomic_and_unknown_names_still_fail_resolution() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    for source in [
        "(declare declaration-ghost 3)",
        "(declare [x])",
        "(declare other/name)",
        "(let [x (declare declaration-ghost)] x)",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Compile(_))),
            "{source}"
        );
        assert!(matches!(
            session.eval("declaration-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
    assert!(matches!(
        session.eval("never-declared"),
        Err(SessionError::Compile(_))
    ));
    session
        .eval("(ns declaration.alias (:require [cljs.core :as c])) (c/declare aliased)")
        .unwrap();
    let value = session.eval("(not (suss.compiler/cell-defined? declaration.alias/aliased))").unwrap();
    session
        .inspect(&value, |mut store, value| {
            assert_eq!(
                sentinel_tag(&mut store, &value)?.unwrap(),
                4
            );
            Ok(())
        })
        .unwrap();
    session
        .eval("(ns declaration.excluded (:refer-clojure :exclude [declare]))")
        .unwrap();
    assert!(matches!(
        session.eval("(declare excluded)"),
        Err(SessionError::Compile(_))
    ));
    session.eval("(cljs.core/declare qualified)").unwrap();
}
