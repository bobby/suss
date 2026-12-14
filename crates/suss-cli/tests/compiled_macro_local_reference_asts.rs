//! Executed source-local AST projections; runtime results cannot classify ASTs.
use super::macro_facts::data;
use serde_json::json;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};

#[test]
fn reference_asts_keep_initializer_scope_metadata_and_variadic_self_identity() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro inspect-reference [binding]
          (let [ast (get (get &env :locals) binding :missing)
                ast (get ast :init)
                info (get ast :info)
                original (get (get (get ast :env) :locals) (get ast :form))
                current (get (get &env :locals) (get ast :form))]
            (list 'quote [(get ast :op) (get ast :local)
              (identical? info original) (identical? info current)
              (get (meta (get ast :name)) :review)
              (get (meta (get ast :form)) :review)
              (get (get ast :init) :val)
              (get ast :variadic?)
              (identical? (get ast :init) (get info :init))])))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"[
          (let [^{:review "declaration"} x 17
                copy ^{:review "reference"} x
                x false]
            (inspect-reference copy))
          ((fn self [x & rest]
             (let [copy self] (inspect-reference copy))) 1 2)
          (try (throw 42) (catch :default thrown
             (let [copy thrown] (inspect-reference copy))))]"#,
                &mut macros,
            )
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.collect().unwrap();
        let actual = data(&bridge.read(&mut session, &value, 0..1).unwrap());
        assert_eq!(
            actual[0],
            json!([
                ["keyword", ":local"],
                ["keyword", ":let"],
                true,
                false,
                "declaration",
                "reference",
                17.0,
                null,
                true
            ])
        );
        assert_eq!(
            actual[1],
            json!([
                ["keyword", ":local"],
                ["keyword", ":fn"],
                true,
                true,
                null,
                null,
                null,
                true,
                true
            ])
        );
        assert_eq!(
            actual[2],
            json!([
                ["keyword", ":local"],
                ["keyword", ":let"],
                true,
                true,
                null,
                null,
                null,
                null,
                true
            ])
        );
    }
}

#[test]
fn local_analysis_does_not_repeat_initializers_or_invocations() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro observe-reference [label binding]
          (let [ast (get (get (get &env :locals) binding) :init)
                info (get ast :info)]
            (list 'quote [label
              [["op" (contains? ast :op) (get ast :op)]
               ["local" (contains? ast :local) (get ast :local)]
               ["arg-id" (contains? ast :arg-id) (get ast :arg-id)]
               ["variadic?" (contains? ast :variadic?) (get ast :variadic?)]]
              [(= info (get (get &env :locals) (get ast :form)))
               (= (get ast :name) (get info :name))
               (= (contains? ast :init) (contains? info :init))
               (= (get ast :init) (get info :init))
               (contains? ast :val) (contains? ast :children)
               (identical? info (get (get &env :locals) (get ast :form)))
               (identical? (get ast :init) (get info :init))]])))"#,
            )
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        let value = session
            .eval_with_macros(
                r#"(def effects 0)
          (let [x (do (set! effects (+ effects 1)) false) copy x]
            [(observe-reference "let" copy) x effects])"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let actual = data(&bridge.read(&mut session, &value, 0..1).unwrap());
        assert_eq!(actual[0][1][0][2], json!(["keyword", ":local"]));
        assert_eq!(actual[1], json!(false));
        assert_eq!(
            actual[2],
            json!(1.0),
            "inspection must not rerun a retained initializer"
        );
        // A local callee is a reference within an invocation. The invocation
        // initializer itself must not acquire the callee's local AST fields.
        macros
            .define(
                r#"(defmacro observe-invocation [binding]
          (let [ast (get (get (get &env :locals) binding) :init)
                callee (get ast :fn) args (get ast :args)]
            (list 'quote [(get ast :children) (get callee :op) (get callee :local)
                          (= 'f (get callee :form))
                          (identical? (get callee :info) (get (get &env :locals) 'f))
                          (vector? args) (count args)])))"#,
            )
            .unwrap();
        let value = session
            .eval_with_macros(
                r#"(def call-effects 0)
          (let [f (fn [] (do (set! call-effects (+ call-effects 1)) 42))
                copy (f)]
            [(observe-reference "invoke" copy) (observe-invocation copy) copy call-effects])"#,
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        let actual = data(&bridge.read(&mut session, &value, 0..1).unwrap());
        assert_eq!(
            actual[0][1],
            json!([
                ["op", true, ["keyword", ":invoke"]],
                ["local", false, null],
                ["arg-id", false, null],
                ["variadic?", false, null]
            ]),
            "source invocation must not acquire its local callee binding fields"
        );
        assert_eq!(
            actual[0][2][4],
            json!(false),
            "no fabricated constant value"
        );
        assert_eq!(
            actual[1],
            json!([
                [["keyword", ":fn"], ["keyword", ":args"]],
                ["keyword", ":local"],
                ["keyword", ":let"],
                true,
                true,
                true,
                0.0
            ]),
            "invocation retains its actual canonical local callee and empty args"
        );
        assert_eq!(actual[2], json!(42.0));
        assert_eq!(actual[3], json!(1.0), "invocation executes exactly once");
    }
}
