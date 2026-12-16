use serde_json::{Value, json};
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use suss_reader::forms::{Form, Kind};

// Lossless projection for this corpus. Reader locations and symbol metadata are
// intentionally outside its scope. Unknown data kinds fail rather than match.
fn data(form: &Form) -> Value {
    match &form.kind {
        Kind::Nil => Value::Null,
        Kind::Bool(value) => json!(value),
        Kind::Long(value) => json!(value),
        Kind::Number(value) => json!(value),
        Kind::String(value) => json!(String::from_utf16(value).unwrap()),
        Kind::Symbol(symbol) => json!([
            "symbol",
            symbol
                .namespace
                .as_ref()
                .map_or_else(|| symbol.name.clone(), |ns| format!("{ns}/{}", symbol.name))
        ]),
        Kind::Vector(items) => json!(["vector", items.iter().map(data).collect::<Vec<_>>()]),
        Kind::Set(items) => {
            let mut items = items.iter().map(data).collect::<Vec<_>>();
            items.sort_by_key(Value::to_string);
            json!(["set", items])
        }
        _ => panic!("unsupported decoded source inference projection: {form:?}"),
    }
}
fn canonical(mut value: Value) -> Value {
    if let Value::Number(number) = &value {
        // Integral JSON numbers are longs, others binary64 doubles. Booleans
        // remain a distinct kind.
        return match number.as_i64() {
            Some(number) => json!(number),
            None => json!(number.as_f64().unwrap()),
        };
    }
    if let Value::Array(items) = &mut value {
        for item in items.iter_mut() {
            *item = canonical(item.take());
        }
        if items.len() == 2 && items.first() == Some(&json!("set")) {
            items[1]
                .as_array_mut()
                .unwrap()
                .sort_by_key(Value::to_string);
        }
    }
    value
}

#[test]
fn compiled_source_invocation_tags_distinguish_global_aggregate_and_local_methods() {
    // Pinned analyzer.cljc retains aggregate :ret-tag on global function vars;
    // direct and local source functions retain individual method tags instead.
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro invocation-tag [name]
          (list 'quote (get (get (get (get &env :locals) name) :init) :tag)))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"
          (def mixed (fn ([] 1) ([x] "s")))
          [(let [observed (mixed)] (invocation-tag observed))
           (let [observed (mixed 2)] (invocation-tag observed))
           (let [f (fn ([] 1) ([x] "s")) observed (f)] (invocation-tag observed))
           (let [f (fn ([] 1) ([x] "s")) observed (f 2)] (invocation-tag observed))
           (let [observed ((fn ([] 1) ([x] "s")))] (invocation-tag observed))
           (mixed) (mixed 2)]"#,
                &mut macros,
            )
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.collect().unwrap();
        let value = bridge.read(&mut session, &value, 0..1).unwrap();
        assert_eq!(
            data(&value),
            canonical(json!([
                "vector",
                [
                    ["symbol", "any"],
                    ["symbol", "any"],
                    ["symbol", "number"],
                    ["symbol", "string"],
                    ["symbol", "number"],
                    1,
                    "s"
                ]
            ]))
        );
    }
}

#[test]
fn inferred_tags_preserve_initializer_effects_on_success_and_failure() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        macros
            .define(
                r#"(defmacro effect-tag [name]
          (let [tag (get (get (get (get &env :locals) name) :init) :tag)]
            [(list 'quote tag) name 'effects]))"#,
            )
            .unwrap();
        let effect = session
            .eval_with_macros(
                r#"(def effects 0)
          (let [observed (do (set! effects (+ effects 1)) (+ 2 1))]
            (effect-tag observed))"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let effect = bridge.read(&mut session, &effect, 0..1).unwrap();
        assert_eq!(
            data(&effect),
            canonical(json!(["vector", [["symbol", "number"], 3, 1]])),
            "inferred number; initializer effects run once"
        );
        let thrown = session
            .eval_with_macros(
                r#"[(try (let [observed (do (set! effects (+ effects 1)) (+ "a" 1))]
                   (effect-tag observed))
                 (catch :default e (ex-message e)))
               effects]"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let thrown = bridge.read(&mut session, &thrown, 0..1).unwrap();
        assert_eq!(
            data(&thrown),
            canonical(json!(["vector", ["+ requires number operands", 2]])),
            "a non-number + operand throws after its initializer effects run once"
        );
    }
}
