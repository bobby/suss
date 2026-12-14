//! Clojure exception construction and propagation through both compiled phases.
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn exceptions_match_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/error-constructor-cases.json"),
            None,
            &mut session,
        );
    }
}
