//! `str`, deftype fields and the bootstrap string buffer.
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
// Host comparisons use decoded values and binary64 bits, never guest equality.
fn raw_helper_tag(form: &suss_reader::forms::Form) -> serde_json::Value {
    use serde_json::json;
    use suss_reader::forms::Kind;
    assert!(
        form.metadata.is_empty(),
        "unexpected raw observation metadata"
    );
    match &form.kind {
        Kind::String(value) => {
            json!({"tag":"string", "units":value})
        }
        Kind::Nil => json!({"tag":"nil"}),
        Kind::Bool(value) => json!({"tag":"bool", "value":value}),
        Kind::Long(value) => json!({"tag":"long", "value":value}),
        Kind::Number(value) => json!({"tag":"f64", "bits":format!("{:016x}", value.to_bits())}),
        Kind::Vector(items) => {
            json!({"tag":"vector", "items":items.iter().map(raw_helper_tag).collect::<Vec<_>>()})
        }
        Kind::Map(items) => {
            assert_eq!(items.len() % 2, 0, "complete decoded map entries");
            json!({"tag":"map", "entries":items.chunks_exact(2).map(|entry|
                vec![raw_helper_tag(&entry[0]), raw_helper_tag(&entry[1])]).collect::<Vec<_>>()})
        }
        Kind::Keyword(key) => json!({"tag":"keyword",
            "namespace":match &key.namespace {
                None => json!({"tag":"nil"}),
                Some(name) => json!({"tag":"string", "units":name.encode_utf16().collect::<Vec<_>>()}),
            },
            "name":{"tag":"string", "units":key.name.encode_utf16().collect::<Vec<_>>()}}),
        other => panic!("unsupported raw helper observation: {other:?}"),
    }
}

#[test]
fn str_and_fields_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/string-field-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/string-field.cljc")),
            &mut session,
        );
    }
}

#[test]
fn sole_host_callable_retains_buffer_and_captured_values_across_gc() {
    use suss_cli::portable_macro_data::FormBridge;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        let bridge = FormBridge::new(&mut session).unwrap();
        let callable = session.eval("(let [captured [17 23] b (bootstrap-string-buffer)] (fn [x] (.append b (get captured 1) x) (.toString b)))").unwrap();
        session.collect().unwrap();
        for expected in ["23!", "23!23!", "23!23!23!"] {
            let input = session.eval("\"!\"").unwrap();
            let result = session.invoke(&callable, &[&input]).unwrap();
            session.collect().unwrap();
            let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
            assert_eq!(
                raw_helper_tag(&decoded),
                serde_json::json!({
                    "tag":"string", "units":expected.encode_utf16().collect::<Vec<_>>()
                })
            );
        }
    }
}
