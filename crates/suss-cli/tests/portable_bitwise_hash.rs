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
/// An expected number compares by `num`: integral values are longs.
impl PartialEq<f64> for Number {
    fn eq(&self, expected: &f64) -> bool {
        *self == num(*expected)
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

#[test]
fn bitwise_hash_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/bitwise-hash-cases.json"),
            None,
            &mut session,
        );
    }
}

fn bitwise_number(session: &mut Session, source: &str) -> Number {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| exact_number(&mut store, &value))
        .unwrap()
}

#[test]
fn bitwise_bad_arities_fail_with_spans_and_no_partial_publication() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    for body in [
        "(int)",
        "(int 1 2)",
        "(bit-and)",
        "(bit-and 7)",
        "(bit-not 1 2)",
        "(unsigned-bit-shift-right 1)",
    ] {
        let source = format!("(do (def bitwise_unpublished 7) {body})");
        let SessionError::Compile(error) = session.eval(&source).unwrap_err() else {
            panic!("expected compile error: {source}");
        };
        assert!(error.span.start < error.span.end && error.span.end <= source.len());
        assert!(session.eval("bitwise_unpublished").is_err());
        assert_eq!(bitwise_number(&mut session, "(int -1)"), -1.0);
    }
    // The accepted arity contract diagnoses these separately from pinned JS
    // captured wrappers' off-arity fill/ignore behavior; no differential claim.
    for source in [
        "(let [f int] (f))",
        "(let [f int] (f 1 2))",
        "(let [f bit-and] (f 1))",
        "(imul 1)",
    ] {
        assert!(session.eval(source).is_err(), "{source}");
        assert_eq!(bitwise_number(&mut session, "(bit-xor 7 3)"), 4.0);
    }
}

#[test]
fn bitwise_macro_folds_preserve_throw_order_and_computed_calls_evaluate_all_args() {
    let mut session = Session::new().unwrap();
    session.eval("(def bitwise_trace 0)").unwrap();
    // Object coercion is explicitly unsupported. Nested macro pair conversion
    // fails before the third operand; computed function arguments precede it.
    for (source, expected) in [
        ("(bit-or (fn [] 0) 1 (do (def bitwise_trace 7) 2))", 0.0),
        (
            "(let [f bit-or] (f (fn [] 0) 1 (do (def bitwise_trace 7) 2)))",
            7.0,
        ),
    ] {
        session.eval("(def bitwise_trace 0)").unwrap();
        assert!(session.eval(source).is_err());
        assert_eq!(bitwise_number(&mut session, "bitwise_trace"), expected);
        session.collect().unwrap();
        assert_eq!(bitwise_number(&mut session, "(bit-or 1 2 4)"), 7.0);
    }
}

#[test]
fn bitwise_alias_exclusion_and_both_compilation_phases_are_explicit() {
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    let mut session = Session::new().unwrap();
    session
        .eval("(ns bitwise.alias (:require [cljs.core :as c]))")
        .unwrap();
    assert_eq!(bitwise_number(&mut session, "(c/bit-or 1 2 4)"), 7.0);
    session.eval("(ns bitwise.excluded (:refer-clojure :exclude [bit-or])) (def bit-or (fn [x y] (+ x y)))").unwrap();
    assert_eq!(bitwise_number(&mut session, "(bit-or 1 1)"), 2.0);
    assert_eq!(bitwise_number(&mut session, "(cljs.core/bit-or 1 1)"), 1.0);
    for phase in [Phase::Runtime, Phase::Macro] {
        let fragment = prepare_fragment("(bit-or 1 2 4)", &Environment::default(), phase).unwrap();
        suss_compile::runtime_abi::verify_artifact(
            &fragment.wasm,
            &suss_compile::runtime_abi::Manifest::default(),
        )
        .unwrap();
    }
}

#[test]
fn captured_variadic_bitwise_body_keeps_core_reducer_under_user_redefinition() {
    // These are Suss direct-link probes. The public Var may be replaced,
    // but a previously captured core function retains its own reducer.
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        for (operator, expected) in [("bit-or", 7.0), ("bit-and", 0.0), ("bit-xor", 7.0), ("bit-and-not", 1.0)] {
            let source = format!(
                "(let [f {operator}] (with-redefs [suss.core/{operator} (fn [x y] (+ x y 100))] (f 1 2 4)))"
            );
            assert_eq!(bitwise_number(&mut session, &source), expected, "{source}");
            session.collect().unwrap();
        }
        let source = "(let [f bit-or] (with-redefs [suss.core/bit-or (fn [x y] (alter-var-root #'suss.core/bit-or (constantly (fn [x y] 999))) (+ x y 100))] (f 1 2 4 8)))";
        assert_eq!(bitwise_number(&mut session, source), 15.0);
        assert_eq!(bitwise_number(&mut session, "(bit-or 1 2 4)"), 7.0);
    }
}

#[test]
fn variadic_bitwise_reducers_ignore_user_redefinition_and_recover_after_gc() {
    let mut session = Session::new().unwrap();
    session.eval("(def bitwise_saved bit-or)").unwrap();
    session.collect().unwrap();
    // No tail arguments: the original pair succeeds without reading a reducer.
    assert_eq!(
        bitwise_number(
            &mut session,
            "(with-redefs [cljs.core/bit-or nil] (bitwise_saved 1 2))"
        ),
        3.0
    );
    // Direct linking: redefinition of the public var does not reach
    // the variadic body's reducer.
    for replacement in ["nil", "(fn [x] x)", "(fn [x y] (throw 29))"] {
        let source =
            format!("(with-redefs [cljs.core/bit-or {replacement}] (bitwise_saved 1 2 4))");
        assert_eq!(bitwise_number(&mut session, &source), 7.0, "{source}");
        session.collect().unwrap();
        assert_eq!(bitwise_number(&mut session, "(bitwise_saved 1 2 4)"), 7.0);
    }
    assert_eq!(
        bitwise_number(
            &mut session,
            "(try (binding [cljs.core/bit-or (fn [x y] (+ x y 100))] 0) (catch :default e (bitwise_saved 1 2 4)))"
        ),
        7.0
    );
    session.collect().unwrap();
    assert_eq!(bitwise_number(&mut session, "(bitwise_saved 1 2 4)"), 7.0);
}
