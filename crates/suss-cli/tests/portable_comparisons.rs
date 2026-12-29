//! Comparison operators against JVM Clojure (#597), plus Suss's own arity,
//! naming, fuel and large-argument behaviour.
use suss_compile::portable_session::gc::*;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::{Session, SessionError, SessionOptions, SessionValue};
use suss_compile::portable_session::sentinel_tag;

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
fn number(session: &mut Session, value: &SessionValue) -> Number {
    session
        .inspect(value, |mut store, value| {
            exact_number(&mut store, &value)
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> Number {
    let value = session.eval(source).unwrap();
    number(session, &value)
}
fn eval_bool(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            match sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean {other}"),
            }
        })
        .unwrap()
}

/// First-class and inline comparisons, their operand evaluation and
/// non-number operands, as JVM Clojure in both phases (#597).
#[test]
fn comparisons_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/comparison-cases.json"), None, &mut session);
    }
}

/// A user namespace's comparison functions, aliased and referred (#597).
#[test]
fn referred_and_aliased_user_comparisons_match_jvm_clojure_in_both_phases() {
    let options = || SessionOptions {
        source_paths: vec![concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/oracle/preludes").into()],
        ..Default::default()
    };
    for mut session in [
        Session::new_repl_with_options(options()).unwrap(),
        Session::new_macro_with_options(options()).unwrap(),
    ] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/comparison-refers.json"),
            Some(include_str!("../../../tests/oracle/preludes/comparison-refers.cljc")),
            &mut session,
        );
    }
}

/// The message of the language error `source` throws; the session has no
/// core, so the error is caught and its message read from the error struct.
fn thrown(session: &mut Session, source: &str) -> String {
    let error = session
        .eval(&format!("(try {source} (catch :default e e))"))
        .unwrap();
    session
        .inspect(&error, |mut store, value| {
            let error = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
            let message = error.rooted_field(&mut store, 1)?;
            let message = message.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            Ok(String::from_utf16(
                &message
                    .elems(&mut store)?
                    .map(|unit| unit.unwrap_i32() as u16)
                    .collect::<Vec<_>>(),
            )
            .unwrap())
        })
        .unwrap()
}

#[test]
fn comparison_macro_arity_unary_evaluation_and_lexical_shadowing_remain_distinct_from_values() {
    let mut session = Session::new().unwrap();
    for name in ["<", "<=", ">", ">=", "=="] {
        // A unary comparison evaluates its operand, so its throw escapes (#294).
        assert!(matches!(
            session.eval(&format!("({name} (throw 7))")),
            Err(SessionError::Language(_))
        ));
        assert!(eval_bool(&mut session, &format!("({name} 7)")));
        assert!(matches!(
            session.eval(&format!("({name})")),
            Err(SessionError::Compile(_))
        ));
        let original = session.eval(name).unwrap();
        session.collect().unwrap();
        assert!(matches!(
            session.invoke(&original, &[]),
            Err(SessionError::Language(_))
        ));
        assert_eq!(
            eval_number(
                &mut session,
                &format!("(let [{name} (fn [x] 77)] ({name} 1))")
            ),
            num(77.0)
        );
        let argument = session.eval("##NaN").unwrap();
        let result = session.invoke(&original, &[&argument]).unwrap();
        let sentinel = session
            .inspect(&result, |mut store, value| {
                Ok(sentinel_tag(&mut store, &value)?.unwrap())
            })
            .unwrap();
        assert_eq!(sentinel, 4);
    }
}

#[test]
fn comparison_macro_and_runtime_names_preserve_aliases_user_shadowing_and_gc() {
    let mut session = Session::new().unwrap();
    // Explicit refers conflict with an own declaration under the accepted
    // namespace contract. Auto-referred core values permit user shadowing.
    assert!(matches!(
        session.eval(
            "(ns comparison-conflict (:require [cljs.core :refer [<]])) (def < (fn [x y] 77))"
        ),
        Err(SessionError::Compile(_))
    ));
    session
        .eval("(ns comparison-consumer (:require [cljs.core :as c])) (def retained <)")
        .unwrap();
    session.eval("(def < (fn [x y] 77))").unwrap();
    assert_eq!(eval_number(&mut session, "(< 1 2)"), num(77.0));
    assert!(eval_bool(&mut session, "(c/< 1 2)"));
    assert!(eval_bool(&mut session, "(let [f retained] (f 1 2))"));
    let function = session.eval("retained").unwrap();
    session.eval("(def retained nil)").unwrap();
    session.collect().unwrap();
    let left = session.eval("1").unwrap();
    let right = session.eval("2").unwrap();
    let value = session.invoke(&function, &[&left, &right]).unwrap();
    let sentinel = session
        .inspect(&value, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(sentinel, 4);
    session
        .eval("(ns comparison-excluded (:refer-clojure :exclude [<]))")
        .unwrap();
    assert!(matches!(
        session.eval("(< 1 2)"),
        Err(SessionError::Compile(_))
    ));
    assert!(eval_bool(&mut session, "(cljs.core/< 1 2)"));
}

#[test]
fn comparison_utf16_prefix_loop_has_fuel_recovery_and_typed_coercion_errors() {
    let mut session = Session::new().unwrap();
    assert_eq!(
        thrown(&mut session, "(< \"a\" \"b\")"),
        "< requires number operands"
    );
    // Shipped core keeps the coercing comparison that owns the UTF-16 loop.
    let function = session.eval_privileged("(fn [a b] (< a b))").unwrap();
    let text = "😀".repeat(4096);
    let left = session.eval(&format!("\"{text}\"")).unwrap();
    let right = session.eval(&format!("\"{text}x\"")).unwrap();
    session.collect().unwrap();
    session.set_operation_fuel(5000);
    let SessionError::Trap(error) = session.invoke(&function, &[&left, &right]).unwrap_err() else {
        panic!("expected UTF-16 comparison fuel exhaustion")
    };
    assert_eq!(
        error.downcast_ref::<wasmtime::Trap>(),
        Some(&wasmtime::Trap::OutOfFuel)
    );
    session.collect().unwrap();
    session.set_operation_fuel(1_000_000);
    let answer = session.invoke(&function, &[&left, &right]).unwrap();
    let sentinel = session
        .inspect(&answer, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(sentinel, 4);
    session.eval("(deftype ComparisonBad [])").unwrap();
    assert!(matches!(
        session.eval("(< (ComparisonBad.) 2)"),
        Err(SessionError::Language(_))
    ));
    assert!(eval_bool(&mut session, "(< 1 2)"));
}

#[test]
fn large_comparisons_execute_runtime_alias_and_direct_form_without_truncating_arguments() {
    let mut session = Session::new().unwrap();
    let args = (0..300)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(eval_bool(&mut session, &format!("(let [f <] (f {args}))")));
    assert!(eval_bool(&mut session, &format!("(< {args})")));
    // The final pair must participate too; a truncated prefix would be true.
    let late_equal = (0..299).chain(std::iter::once(298))
        .map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
    assert!(!eval_bool(&mut session, &format!("(< {late_equal})")));
    assert!(eval_bool(&mut session, "(< 1 2)"));
}

#[test]
fn session_namespaces_match_comparison_prelude_without_provider_files() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session
            .eval(concat!(
                include_str!("../../../tests/oracle/preludes/comparison_provider.cljc"),
                "\n",
                include_str!("../../../tests/oracle/preludes/comparison-refers.cljc"),
            ))
            .unwrap();
        session.collect().unwrap();
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/comparison-refers.json"),
            None,
            &mut session,
        );
    }
}
