use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn public_reduce_dispatch_and_source_order_match_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/reduction-dispatch-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/reduction-dispatch.cljc")),
            &mut session,
        );
    }
}
