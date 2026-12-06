//! Reify against JVM Clojure; missing macro support is a failure.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;

/// Reify captures, metadata, per-site types, protocol dispatch and method
/// recur match JVM Clojure in both phases (#597).
#[test]
fn reify_preserves_capture_metadata_and_nominal_identity_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/reify-prerequisite-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/reify.cljc")),
            &mut session,
        );
    }
}

#[test]
fn reified_object_retains_capture_with_only_host_handle_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        let object = session
            .eval("(let [captured [17 23]] (reify Object (value [_] (nth captured 1))))")
            .unwrap();
        session.collect().unwrap();
        let projection = session.eval("(fn [object] (.value object))").unwrap();
        let result = session.invoke(&projection, &[&object]).unwrap();
        session.collect().unwrap();
        let bridge = suss_cli::portable_macro_data::FormBridge::new(&mut session).unwrap();
        let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
        let suss_reader::forms::Kind::Long(actual) = decoded.into_parts().2 else {
            panic!("captured vector field")
        };
        assert_eq!(actual, 23);
    }
}
