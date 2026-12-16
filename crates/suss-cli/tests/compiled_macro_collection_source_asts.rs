//! Genuine collection source nodes and child edges, independently decoded.
use suss_test_support::compilation_fuel;
use serde_json::json;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use super::macro_facts::datum;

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
