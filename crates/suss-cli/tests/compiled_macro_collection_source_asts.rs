//! Genuine collection source nodes and child edges, independently decoded.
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

#[test]
fn unordered_literal_ast_edges_and_runtime_effects_preserve_textual_order() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros.set_operation_fuel(compilation_fuel::COMPILATION_FUEL);
        macros.define(r#"(defmacro ordered-source [binding]
          (let [ast (get (get (get &env :locals) binding) :init)
                collect (fn [nodes]
                  (loop [nodes (seq nodes) result []]
                    (if nodes
                      (let [child (first nodes)]
                        (recur (next nodes) (conj result [(get child :op) (get (get child :ret) :form)])))
                      result)))]
            (list 'quote [(get ast :op) (collect (get ast :items))
                         (collect (get ast :keys)) (collect (get ast :vals))])))"#).unwrap();
        session.eval("(def ordered-effects [])").unwrap();
        for map in [false, true] {
            session.eval("(set! ordered-effects [])").unwrap();
            let mut entries = Vec::new();
            for index in 0..9 {
                let marker = if map { index * 2 } else { index };
                entries.push(format!(
                    "(do (set! ordered-effects (conj ordered-effects {marker})) {index})"
                ));
                if map {
                    entries.push(format!(
                        "(do (set! ordered-effects (conj ordered-effects {})) {})",
                        marker + 1,
                        index + 100
                    ));
                }
            }
            let literal = format!(
                "{}{}{}",
                if map { "{" } else { "#{" },
                entries.join(" "),
                "}"
            );
            let value = session
                .eval_with_macros(
                    &format!("(let [copy {literal}] (ordered-source copy))"),
                    &mut macros,
                )
                .unwrap();
            session.collect().unwrap();
            let observation = FormBridge::new(&mut session)
                .unwrap()
                .read(&mut session, &value, 0..1)
                .unwrap();
            let rows = |offset| {
                json!([
                    "vector",
                    (0..9)
                        .map(|i| json!(["vector", [["keyword", ":do"], (i + offset) as f64]]))
                        .collect::<Vec<_>>()
                ])
            };
            let empty = json!(["vector", []]);
            let expected = if map {
                json!(["vector", [["keyword", ":map"], empty, rows(0), rows(100)]])
            } else {
                json!(["vector", [["keyword", ":set"], rows(0), empty, empty]])
            };
            assert_eq!(datum(&observation), expected);
            let effects = session.eval("ordered-effects").unwrap();
            session.collect().unwrap();
            let effects = FormBridge::new(&mut session)
                .unwrap()
                .read(&mut session, &effects, 0..1)
                .unwrap();
            assert_eq!(
                datum(&effects),
                json!([
                    "vector",
                    (0..if map { 18 } else { 9 })
                        .map(|i| i as f64)
                        .collect::<Vec<_>>()
                ]),
                "every entry runs once in textual order"
            );
        }
    }
}

#[test]
fn empty_do_source_return_retains_context_and_nil_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro empty-source [binding]
          (let [outer (get (get (get &env :locals) binding) :init)
                ast (if (seq (get outer :statements)) (first (get outer :statements)) outer)
                ret (get ast :ret)]
            (list 'quote [(get ast :op) (get (get ast :env) :context)
                         (get ast :tag) (get ret :op) (get (get ret :env) :context)
                         (get ret :tag) (contains? ret :val) (get ret :val)])))"#,
            )
            .unwrap();
        for (initializer, context) in [("(do)", ":expr"), ("(do (do) nil)", ":statement")] {
            let value = session
                .eval_with_macros(
                    &format!("(let [copy {initializer}] [copy (empty-source copy)])"),
                    &mut macros,
                )
                .unwrap();
            session.collect().unwrap();
            let form = FormBridge::new(&mut session)
                .unwrap()
                .read(&mut session, &value, 0..1)
                .unwrap();
            assert_eq!(
                datum(&form),
                json!([
                    "vector",
                    [
                        null,
                        [
                            "vector",
                            [
                                ["keyword", ":do"],
                                ["keyword", context],
                                ["symbol", "clj-nil"],
                                ["keyword", ":const"],
                                ["keyword", context],
                                ["symbol", "clj-nil"],
                                true,
                                null
                            ]
                        ]
                    ]
                ]),
                "empty do context and executed nil for {initializer}"
            );
        }
    }
}
