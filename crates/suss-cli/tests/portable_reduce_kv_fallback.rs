//! reduce-kv on a map type without its own kv-reduce falls back to reducing
//! its entries, as in JVM Clojure (#244).
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;

/// The fallback behaves as JVM Clojure's in both phases (#597).
#[test]
fn public_reduce_kv_fallback_matches_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/reduce-kv-fallback-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/reduce-kv-fallback.cljc")),
            &mut session,
        );
    }
}
