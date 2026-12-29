//! `get` on a string matches JVM Clojure; String.charAt member identity.
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn get_on_a_string_matches_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/string-get-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/string-get.cljc")),
            &mut session,
        );
    }
}
#[test]
fn char_at_public_method_identity_is_canonical_shared_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let first = session.eval("(.-charAt \"old\")").unwrap();
        let reference = session
            .inspect(&first, |mut store, value| {
                value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        session.collect().unwrap();
        let second = session.eval("(.-charAt \"new\")").unwrap();
        session.collect().unwrap();
        assert!(
            session
                .inspect(&second, |store, value| wasmtime::Rooted::ref_eq(
                    &store,
                    &reference,
                    &value.unwrap_anyref().unwrap().unwrap_rooted()
                ))
                .unwrap()
        );
    }
}
