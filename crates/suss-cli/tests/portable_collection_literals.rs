use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

/// An exact runtime number: a long, or a double by its bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Number {
    Long(i64),
    Double(u64),
}
/// The expected number for `value`: integral values are longs, as in Clojure.
fn num(value: f64) -> Number {
    if value.is_finite()
        && value.fract() == 0.0
        && !(value == 0.0 && value.is_sign_negative())
        && value.abs() < 9_223_372_036_854_775_808.0
    {
        Number::Long(value as i64)
    } else {
        Number::Double(value.to_bits())
    }
}
fn exact_number(store: impl wasmtime::AsContextMut, value: &wasmtime::Val) -> wasmtime::Result<Number> {
    Ok(
        match suss_compile::portable_session::runtime_number(store, value)?
            .expect("expected a runtime number")
        {
            suss_compile::portable_session::RuntimeNumber::Long(value) => Number::Long(value),
            suss_compile::portable_session::RuntimeNumber::Double(value) => {
                Number::Double(value.to_bits())
            }
        },
    )
}

fn boolean(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            let bits = suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap();
            Ok(match bits {
                2 => false,
                4 => true,
                other => panic!("Boolean layout {other}"),
            })
        })
        .unwrap()
}

#[test]
fn vector_literal_normalizes_entries_once_before_constructor_invocation() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    // Original development-only constructor fixture for the compiler boundary.
    // This is not a production PersistentVector implementation or M4 acceptance.
    session.enter_namespace("suss.core").unwrap();
    session.eval("(deftype PersistentVector [meta cnt shift root tail __hash]) (set! (.-EMPTY_NODE PersistentVector) (reify))").unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def literal-order 0)").unwrap();
    session.eval("(def literal-result [(do (def literal-order (+ (* literal-order 10) 1)) 17) (do (def literal-order (+ (* literal-order 10) 2)) 19)])").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (= literal-order 12) (= (.-cnt literal-result) 2) (= (aget (.-tail literal-result) 0) 17) (= (aget (.-tail literal-result) 1) 19))"));
}

#[test]
fn collection_literals_match_jvm_clojure_or_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/collection-literal-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/collection-literal.cljc")),
            &mut session,
        );
    }
}

#[test]
fn large_vector_method_is_captured_before_entry_property_mutation() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("suss.core").unwrap();
    session.eval("(deftype PersistentVector [meta cnt shift root tail __hash]) (set! (.-fromArray PersistentVector) (fn [xs no-clone] (PersistentVector. nil (alength xs) 5 no-clone xs nil)))").unwrap();
    session.enter_namespace("user").unwrap();
    let entries = std::iter::once(
        "(do (set! (.-fromArray suss.core/PersistentVector) (fn [_ _] (throw 23))) 17)".to_owned(),
    )
    .chain((1..32).map(|i| i.to_string()))
    .collect::<Vec<_>>()
    .join(" ");
    session
        .eval(&format!("(def literal-large [{entries}])"))
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(and (= (.-cnt literal-large) 32) (true? (.-root literal-large)) (= (aget (.-tail literal-large) 0) 17) (= (aget (.-tail literal-large) 31) 31))"));
    use suss_cli::portable_session::SessionError;
    let Err(SessionError::Language(thrown)) = session.eval(&format!("[{entries}]")) else {
        panic!("next lookup uses changed method")
    };
    session
        .inspect(&thrown, |mut store, value| {
            assert_eq!(exact_number(&mut store, &value)?, num(23.0));
            Ok(())
        })
        .unwrap();
}

#[test]
fn small_vector_captures_constructor_and_empty_node_before_entry_redefinition() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("suss.core").unwrap();
    session.eval("(deftype PersistentVector [meta cnt shift root tail __hash]) (set! (.-EMPTY_NODE PersistentVector) 17)").unwrap();
    // Ordinary source sessions have no shipped Var helpers. Install the
    // test replacement from the namespace that owns the definition.
    session.enter_namespace("suss.core").unwrap();
    session.eval("(def install-test-root (fn [v] (def PersistentVector v)))").unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def literal-original-vector suss.core/PersistentVector) (deftype LiteralReplacement [meta cnt shift root tail __hash]) (set! (.-EMPTY_NODE LiteralReplacement) 23)").unwrap();
    session.eval("(def literal-before [(do (suss.core/install-test-root LiteralReplacement) (set! (.-EMPTY_NODE literal-original-vector) 19) 31)])").unwrap();
    session.collect().unwrap();
    assert!(boolean(
        &mut session,
        "(and (instance? literal-original-vector literal-before) (= (.-root literal-before) 17) (= (aget (.-tail literal-before) 0) 31))"
    ));
    session.eval("(def literal-after [37])").unwrap();
    session.collect().unwrap();
    assert!(boolean(
        &mut session,
        "(and (instance? LiteralReplacement literal-after) (= (.-root literal-after) 23) (= (aget (.-tail literal-after) 0) 37))"
    ));
}

#[test]
fn missing_literal_classes_fail_before_initializer_effects_or_publication() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def literal-effects 0) (def literal-owned 17)")
        .unwrap();
    let source = "(def literal-owned [(do (def literal-effects 1) 19)])";
    let Err(SessionError::Compile(error)) = session.eval(source) else {
        panic!("missing constructor diagnostic")
    };
    assert_eq!(&source[error.span], "[(do (def literal-effects 1) 19)]");
    assert!(error.message.contains("suss.core/PersistentVector"));
    session.collect().unwrap();
    assert!(boolean(
        &mut session,
        "(and (== literal-effects 0) (== literal-owned 17))"
    ));
}

#[test]
fn thrown_map_and_set_entries_stop_later_effects_and_construction() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("suss.core").unwrap();
    session.eval("(deftype PersistentHashMap []) (deftype PersistentHashSet []) (set! (.-createWithCheck PersistentHashMap) (fn [_] (throw 99))) (set! (.-createWithCheck PersistentHashSet) (fn [_] (throw 99)))").unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def literal-effects 0)").unwrap();
    let mut entries = vec![
        "(do (def literal-effects 1) 17) (do (def literal-effects 12) 19)".to_owned(),
        "(do (def literal-effects 123) 23) (throw 29)".to_owned(),
    ];
    entries.extend((2..9).map(|i| format!("(do (def literal-effects 999) {i}) {i}")));
    assert!(boolean(
        &mut session,
        &format!(
            "(try {{{}}} (catch :default e (= e 29)))",
            entries.join(" ")
        )
    ));
    session.collect().unwrap();
    assert!(boolean(&mut session, "(= literal-effects 123)"));
    assert!(boolean(
        &mut session,
        "(try #{(throw 31) (do (def literal-effects 999) 37)} (catch :default e (= e 31)))"
    ));
    session.collect().unwrap();
    assert!(boolean(&mut session, "(= literal-effects 123)"));
    assert!(boolean(&mut session, "(= (+ 17 19) 36)"));
}
