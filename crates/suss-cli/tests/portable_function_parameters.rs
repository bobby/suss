//! Parameter patterns against JVM Clojure, plus a destructured callable's
//! retained captures across GC.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;

/// Vector and map patterns, defaults, effect order and recur behave as JVM
/// Clojure's in both phases (#597).
#[test]
fn function_parameters_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/function-parameter-cases.json"), None, &mut session);
    }
}

#[test]
fn destructured_callable_sole_host_handle_retains_default_captures_after_gc() {
    use suss_cli::portable_macro_data::FormBridge;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        let callable = session.eval("(let [captured [17 23]] (fn [[x] {:keys [y] :or {y (nth captured 1)}}] [x y (nth captured 0)]))").unwrap();
        session.collect().unwrap();
        for (map, expected) in [
            ("{}", serde_json::json!([31, 23, 17])),
            ("{:y false}", serde_json::json!([31, false, 17])),
            ("{:y nil}", serde_json::json!([31, null, 17])),
        ] {
            let vector = session.eval("[31]").unwrap();
            let map = session.eval(map).unwrap();
            session.collect().unwrap();
            let result = session.invoke(&callable, &[&vector, &map]).unwrap();
            session.collect().unwrap();
            let bridge = FormBridge::new(&mut session).unwrap();
            let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
            let suss_reader::forms::Kind::Vector(items) = decoded.into_parts().2 else {
                panic!("source vector result")
            };
            assert_eq!(items.len(), 3);
            for (actual, expected) in items.iter().zip(expected.as_array().unwrap()) {
                match &actual.kind {
                    suss_reader::forms::Kind::Long(value) => {
                        assert_eq!(*value, expected.as_i64().unwrap())
                    }
                    suss_reader::forms::Kind::Bool(value) => {
                        assert_eq!(*value, expected.as_bool().unwrap())
                    }
                    suss_reader::forms::Kind::Nil => assert!(expected.is_null()),
                    other => panic!("unexpected independently decoded value: {other:?}"),
                }
            }
        }
    }
}
