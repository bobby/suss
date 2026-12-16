//! Constructor source facts, child edges and once-only field initialization.
use serde_json::json;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use super::macro_facts::datum;

#[test]
fn constructor_operation_and_children_fit_default_fuel_in_both_caller_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        // Exercise production defaults independently of the large recursive corpus.
        assert_eq!(session.options().fuel_per_operation, 10_000_000);
        macros
            .define(
                r#"(defmacro constructor-facts [local]
          (let [ast (get (get (get &env :locals) local) :init)]
            (list 'quote [(get ast :op) (get ast :children)])))"#,
            )
            .unwrap();
        let value = session.eval_with_macros(
            "(deftype DefaultFuelConstructor [x]) (let [value (new DefaultFuelConstructor 42)] [(constructor-facts value) (.-x value)])",
            &mut macros,
        ).unwrap();
        session.collect().unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        let form = bridge.read(&mut session, &value, 0..1).unwrap();
        assert_eq!(
            datum(&form),
            json!([
                "vector",
                [
                    [
                        "vector",
                        [
                            ["keyword", ":new"],
                            ["vector", [["keyword", ":class"], ["keyword", ":args"]]]
                        ]
                    ],
                    42.0
                ]
            ])
        );
    }
}
