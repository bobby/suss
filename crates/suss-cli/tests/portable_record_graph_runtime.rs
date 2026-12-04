//! Full record compiler graph runtime dependencies; authored UNCOMPILED/UNEXECUTED.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use serde_json::{Value, json};
use suss_cli::{portable_macro_data::FormBridge, portable_session::Session};
use suss_reader::forms::{Form, Kind};
fn tagged(form: &Form) -> Value {
    assert!(form.metadata.is_empty(), "unexpected observation metadata");
    match &form.kind {
        Kind::Nil => json!({"tag":"nil"}),
        Kind::Bool(value) => json!({"tag":"bool", "value":value}),
        Kind::Long(value) => json!({"tag":"long", "value":value}),
        Kind::Number(value) => json!({"tag":"f64", "bits":format!("{:016x}",value.to_bits())}),
        Kind::String(units) => json!({"tag":"string", "units":units}),
        Kind::Vector(items) => {
            json!({"tag":"vector", "items":items.iter().map(tagged).collect::<Vec<_>>()})
        }
        other => panic!("unsupported decoded observation {other:?}"),
    }
}
/// The record graph's runtime functions print values and traces as JVM
/// Clojure's in both phases (#597).
#[test]
fn whole_record_graph_runtime_functions_match_jvm_clojure_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/record-graph-runtime-cases.json"), None, &mut session);
    }
}

#[test]
fn composition_partial_and_juxt_retain_sole_host_callback_captures_across_invocations() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        let bridge = FormBridge::new(&mut session).unwrap();
        for (source, expected) in [
            (
                "(let [captured [17 23]] (comp (fn [v] [(get captured 1) v]) vector))",
                json!({"tag":"vector","items":[{"tag":"long","value":23},{"tag":"vector","items":[{"tag":"bool","value":false}]}]}),
            ),
            (
                "(let [captured [17 23]] (partial (fn [captured x] [(get captured 1) x]) captured))",
                json!({"tag":"vector","items":[{"tag":"long","value":23},{"tag":"bool","value":false}]}),
            ),
            (
                "(let [captured [17 23]] (juxt (fn [x] (get captured 1)) (fn [x] x)))",
                json!({"tag":"vector","items":[{"tag":"long","value":23},{"tag":"bool","value":false}]}),
            ),
        ] {
            let callable = session.eval(source).unwrap();
            session.collect().unwrap();
            for _ in 0..3 {
                let input = session.eval("false").unwrap();
                let value = session.invoke(&callable, &[&input]).unwrap();
                session.collect().unwrap();
                assert_eq!(
                    tagged(&bridge.read(&mut session, &value, 0..0).unwrap()),
                    expected
                );
            }
        }
    }
}
