//! Genuine control source nodes and child edges, independently decoded.
use suss_test_support::compilation_fuel;
use serde_json::{Value, json};
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use suss_reader::forms::{Form, Kind};

fn vector(form: &Form) -> &[Form] {
    let Kind::Vector(items) = &form.kind else {
        panic!("expected projection vector: {form:?}")
    };
    items
}
fn datum(form: &Form) -> Value {
    match &form.kind {
        Kind::Nil => Value::Null,
        Kind::Bool(value) => json!(value),
        // The pinned corpus writes every number as a JSON float; an integral
        // one is a Clojure long, so an integral double is marked apart.
        Kind::Long(value) => json!(*value as f64),
        Kind::Number(value)
            if value.is_finite() && value.fract() == 0.0 && value.to_bits() != (-0.0f64).to_bits() =>
        {
            json!(["double", value])
        }
        Kind::Number(value) => json!(value),
        Kind::String(value) => json!(String::from_utf16(value).unwrap()),
        Kind::Symbol(value) => json!(["symbol", value.to_string()]),
        Kind::Keyword(value) => json!([
            "keyword",
            value.namespace.as_ref().map_or_else(
                || format!(":{}", value.name),
                |ns| format!(":{ns}/{}", value.name)
            )
        ]),
        Kind::Vector(values) => json!(["vector", values.iter().map(datum).collect::<Vec<_>>()]),
        Kind::List(values) => json!(["seq", values.iter().map(datum).collect::<Vec<_>>()]),
        Kind::Set(values) => {
            let mut values = values.iter().map(datum).collect::<Vec<_>>();
            values.sort_by_key(Value::to_string);
            json!(["set", values])
        }
        Kind::Map(values) => {
            let mut values = values
                .chunks_exact(2)
                .map(|pair| json!([datum(&pair[0]), datum(&pair[1])]))
                .collect::<Vec<_>>();
            values.sort_by_key(|pair| pair[0].to_string());
            json!(["map", values])
        }
        _ => panic!("unsupported quoted projection: {form:?}"),
    }
}

// A private compiler-generated catch symbol uses Suss's own deterministic
// allocation counter. Keep the raw pinned e16497 observation unchanged and
// compare a separate view with exactly two explicitly checked occurrences.

#[test]
fn function_metadata_keeps_wrapper_and_inner_method_edges() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro inspect-function [binding]
            (let [ast (get (get (get &env :locals) binding) :init)
                  expression (get ast :expr)
                  method (first (get expression :methods))]
              (list 'quote [(get ast :op) (get ast :children)
                            (get expression :op) (get expression :children)
                            (get method :op) (get method :children)])))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"(let [copy ^{:doc "function"} (fn* [x] x)] (inspect-function copy))"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        let actual = bridge.read(&mut session, &value, 0..1).unwrap();
        assert_eq!(
            datum(&actual),
            json!([
                "vector",
                [
                    ["keyword", ":with-meta"],
                    ["vector", [["keyword", ":meta"], ["keyword", ":expr"]]],
                    ["keyword", ":fn"],
                    ["vector", [["keyword", ":methods"]]],
                    ["keyword", ":fn-method"],
                    ["vector", [["keyword", ":params"], ["keyword", ":body"]]]
                ]
            ])
        );
    }
}
