//! Global-reference AST facts come from retained declaration revisions.
use super::macro_facts::data;
use serde_json::json;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};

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

#[test]
fn global_revisions_and_calls_preserve_once_only_evaluation() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        macros
            .define(
                r#"(defmacro observe-revision [binding]
            (let [info (get (get (get (get &env :locals) binding) :init) :info)]
              (get info :doc)))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"
          (def effects 0)
          (def ^{:doc "source declaration"} scalar
            (do (set! effects (+ effects 1)) 42))
          (let [copy scalar changed (def ^{:doc "changed declaration"} scalar false)]
            (observe-revision copy))"#,
                &mut macros,
            )
            .unwrap();
        assert_eq!(
            data(&bridge.read(&mut session, &value, 0..1).unwrap()),
            json!("source declaration")
        );
        // Inspection of the old revision cannot replay its definition or read
        // the new runtime value to fabricate its source type/declaration.
        let live = session.eval("scalar").unwrap();
        session.collect().unwrap();
        assert_eq!(
            data(&bridge.read(&mut session, &live, 0..1).unwrap()),
            json!(false)
        );
        let effects = session.eval("effects").unwrap();
        session.collect().unwrap();
        assert_eq!(
            data(&bridge.read(&mut session, &effects, 0..1).unwrap()),
            json!(1.0),
            "inspection must not replay the captured declaration initializer"
        );
        macros
            .define(
                r#"(defmacro global-call-shape [binding]
          (let [ast (get (get (get &env :locals) binding) :init)]
            (list 'quote [(= (get ast :op) :var)
                          (contains? ast :val)
                          (contains? ast :name) (contains? ast :ns)])))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"(def call-effects 0)
          (def read-global (fn [] (do (set! call-effects (+ call-effects 1)) 42)))
          (let [copy (read-global)] [(global-call-shape copy) copy call-effects])"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let actual = data(&bridge.read(&mut session, &value, 0..1).unwrap());
        assert_eq!(
            actual[0],
            json!([false, false, false, false]),
            "an invocation must not inherit the global callee's var identity or a fabricated constant value"
        );
        assert_eq!(actual[1], json!(42.0));
        assert_eq!(actual[2], json!(1.0), "global call executes exactly once");
    }
}
