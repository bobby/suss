//! Global-reference AST facts come from retained declaration revisions.
use suss_test_support::compilation_fuel;
use serde_json::{Value, json};
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use suss_reader::forms::{Form, Kind};

fn data(form: &Form) -> Value {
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
        Kind::Vector(values) => json!(values.iter().map(data).collect::<Vec<_>>()),
        _ => panic!("unsupported global reference projection: {form:?}"),
    }
}

#[test]
fn resolved_info_copies_identity_fields_and_shares_captured_nested_metadata() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        session.enter_namespace("review-global").unwrap();
        macros.enter_namespace("review-global").unwrap();
        macros
            .define(
                r#"(defmacro inspect-copy [a b]
          (let [left (get (get (get &env :locals) a) :init)
                right (get (get (get &env :locals) b) :init)
                info (get left :info)
                old (get (get (get (get left :env) :ns) :defs) 'value)
                current (get (get (get &env :ns) :defs) 'value)]
            (list 'quote [(identical? info (get right :info))
              (identical? info old)
              (identical? (get info :meta) (get old :meta))
              (identical? (get info :meta) (get current :meta))
              (get info :doc) (get old :ns) (get current :doc)
              (= (get info :name) 'review-global/value)
              (= (get info :ns) 'review-global)
              (contains? old :op)])))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"
          ;; Runtime metadata executes; the captured declaration still contains raw.
          (def raw 'raw)
          (def ^{:doc "before" :ns raw} value 17)
          (let [a value b value changed (def ^{:doc "after"} value false)]
            [(inspect-copy a b) value])"#,
                &mut macros,
            )
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.collect().unwrap();
        assert_eq!(
            data(&bridge.read(&mut session, &value, 0..1).unwrap()),
            json!([
                [
                    false,
                    false,
                    true,
                    true,
                    "before",
                    ["symbol", "raw"],
                    "before",
                    true,
                    true,
                    false
                ],
                false
            ])
        );
        let overlaid = session
            .eval_with_macros(
                r#"(def ^{:top-fn {:meta {:custom true}}} value (fn [] 17))
                    (let [a value b value] (inspect-copy a b))"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        assert_eq!(
            data(&bridge.read(&mut session, &overlaid, 0..1).unwrap()),
            json!([
                false, false, true, true, null, null, null, true, true, false
            ]),
            "resolved copies share the final top-fn metadata overlay"
        );
    }
}
