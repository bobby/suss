//! Genuine control source nodes and child edges, independently decoded.
use super::macro_facts::datum;
use serde_json::json;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};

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

#[test]
fn recur_in_an_operand_is_rejected_and_the_session_recovers() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let error = session
            .eval("(loop [x 1] (+ 0 (let [] (recur 2))))")
            .unwrap_err();
        assert!(format!("{error:?}").contains("tail"));
        session.eval("(def recovered 42)").unwrap();
    }
}
