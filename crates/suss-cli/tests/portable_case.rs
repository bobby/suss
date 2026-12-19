#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::{Session, SessionValue};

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

#[test]
fn scalar_case_evaluates_selector_once_and_only_selected_result() {
    let mut session = Session::new().unwrap();
    session.eval("(def case-effects 0)").unwrap();
    let value = session.eval("(case (do (set! case-effects (+ case-effects 1)) 2) (1 2) 17 (do (set! case-effects 99) 19))").unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
    session.collect().unwrap();
    let value = session.eval("case-effects").unwrap();
    assert_eq!(number(&mut session, &value), num(1.0));
}

/// Scalar, string, boolean and grouped constants, signed zeros, NaN,
/// selector effects, capture, recur and a redefined `=` match JVM Clojure in
/// both phases (#597).
#[test]
fn scalar_case_matches_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/case-cases.json"),
            None,
            &mut session,
        );
    }
}

/// Cases where the bootstrap `case` calls a redefined `=` and JVM Clojure
/// doesn't.
const BOOTSTRAP_EQUALITY: &[(&str, &str)] = &[
    ("generic-ignores-redefined-equality", "#638"),
    ("mixed-ignores-redefined-equality", "#638"),
    ("generic-ignores-redefined-equality-order", "#638"),
    ("generic-redefined-equality-no-effects", "#638"),
    ("generic-group-redefined-equality-no-calls", "#638"),
];

/// The same corpus through plain `Session::eval`, the bootstrap `case`.
#[test]
fn bootstrap_case_matches_jvm_clojure_but_reads_redefined_equality() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_bootstrap_matches_jvm(
            include_str!("../../../tests/oracle/case-cases.json"),
            &mut session,
            BOOTSTRAP_EQUALITY,
        );
    }
}

/// Expanding `case` with an empty group fails as in JVM Clojure 1.12.6,
/// whose expansion calls `max` with no arguments (#597).
#[test]
fn empty_case_group_fails_expansion_as_in_jvm_clojure_in_both_phases() {
    use suss_cli::portable_session::SessionError;
    use suss_compile::portable_macros::CompiledMacros;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        let source = "(def case-macro-ghost 17) (case 1 () 17 19)";
        let Err(error @ SessionError::Compile(_)) = session.eval_with_macros(source, &mut macros) else {
            panic!("expansion failure");
        };
        assert!(error.to_string().contains("Wrong number of args (0) passed to: clojure.core/max"), "{error}");
        let SessionError::Compile(located) = &error else { unreachable!() };
        assert!(located.span.end > located.span.start);
        assert!(matches!(session.eval("case-macro-ghost"), Err(SessionError::Compile(_))));
        session.collect().unwrap();
    }
}

/// The bootstrap `case` rejects an empty group with its own located error,
/// and publishes nothing from the failed fragment.
#[test]
fn empty_case_group_has_exact_located_boundary_without_publication() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    let Err(SessionError::Compile(error)) = session.eval("(def case-ghost 17) (case 1 () 17 19)") else {
        panic!("exact compile boundary");
    };
    assert_eq!(error.message, "case bootstrap requires nonempty groups");
    assert!(error.span.end > error.span.start);
    assert!(matches!(
        session.eval("case-ghost"),
        Err(SessionError::Compile(_))
    ));
}

#[test]
fn case_errors_and_namespace_guards_keep_effects_and_recover_after_gc() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def case-effects 0)").unwrap();
    assert!(matches!(
        session.eval("(case (throw 17) 1 (set! case-effects 1) (set! case-effects 2))"),
        Err(SessionError::Language(_))
    ));
    session.collect().unwrap();
    let value = session.eval("case-effects").unwrap();
    assert_eq!(number(&mut session, &value), num(0.0));
    for source in [
        "(case)",
        "(case 1 1 17)",
        "(case 1 1 17 1 19 23)",
        "(case 1 (1 1) 17 19)",
        "(case 1 x 17 19)",
        "case",
    ] {
        let Err(SessionError::Compile(error)) =
            session.eval(&format!("(def case-ghost 7) {source}"))
        else {
            panic!("located case guard: {source}");
        };
        assert!(error.span.end > error.span.start);
        assert!(matches!(
            session.eval("case-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
    let constants = (0..257)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let value = session.eval(&format!("(case 1 ({constants}) 17 19)")).unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
    // Also reach the final constant, with selector/selected-arm effects once.
    session.eval("(def finite-case-selector 0) (def finite-case-arm 0)").unwrap();
    let value = session.eval(&format!(
        "(case (do (set! finite-case-selector (+ finite-case-selector 1)) 256) ({constants}) (do (set! finite-case-arm (+ finite-case-arm 1)) 17) (throw 91))"
    )).unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
    for source in ["finite-case-selector", "finite-case-arm"] {
        let value = session.eval(source).unwrap();
        assert_eq!(number(&mut session, &value), num(1.0));
    }
    session
        .eval("(ns case.alias (:require [cljs.core :as c]))")
        .unwrap();
    let value = session.eval("(c/case 1 1 17 19)").unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
    session
        .eval("(ns case.excluded (:refer-clojure :exclude [case]))")
        .unwrap();
    assert!(matches!(
        session.eval("(case 1 1 17 19)"),
        Err(SessionError::Compile(_))
    ));
    let value = session.eval("(cljs.core/case 1 1 17 19)").unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
}

/// The bootstrap `case` calls a redefined `=` for boolean constants, which
/// JVM Clojure's doesn't (#638).
#[test]
fn generic_case_throw_restores_equality_and_bounds_are_located() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def case-review-effects 0)").unwrap();
    assert!(matches!(session.eval("(with-redefs [cljs.core/= (fn [a b] (throw 17))] (case true false (set! case-review-effects 1) true (set! case-review-effects 2) (set! case-review-effects 3)))"), Err(SessionError::Language(_))));
    session.collect().unwrap();
    let value = session.eval("case-review-effects").unwrap();
    assert_eq!(number(&mut session, &value), num(0.0));
    let value = session.eval("(case true false 19 true 17 23)").unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
    for (source, message) in [
        ("(case 0 (0 0) 17 19)", "Duplicate case test constant"),
    ] {
        let Err(SessionError::Compile(error)) =
            session.eval(&format!("(def case-review-ghost 7) {source}"))
        else {
            panic!("case boundary");
        };
        assert_eq!(error.message, message);
        assert!(error.span.end > error.span.start);
        assert!(matches!(
            session.eval("case-review-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
    // Clojure governs: long 0 and double -0.0 are distinct case constants.
    for source in ["(case 0 (0 -0.0) 17 19)", "(case -0.0 (0 -0.0) 17 19)"] {
        let value = session.eval(source).unwrap();
        assert_eq!(number(&mut session, &value), num(17.0), "{source}");
    }
    // The same formerly rejected nine-constant source is legitimate finite
    // generic dispatch; selector8 reaches the explicit default19.
    let value = session.eval("(case 8 (false nil 0 1 2 3 4 5 6) 17 19)").unwrap();
    assert_eq!(number(&mut session, &value), num(19.0));
    let closure = session
        .eval("(let [x 17] (case true false (fn [] 19) true (fn [] x) (fn [] 23)))")
        .unwrap();
    session.collect().unwrap();
    let value = session.invoke(&closure, &[]).unwrap();
    assert_eq!(number(&mut session, &value), num(17.0));
}

#[test]
fn keyword_case_groups_follow_pinned_dispatch_and_preserve_selector_effects() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.eval("(def keyword-case-effects 0)").unwrap();
        let value = session.eval("(case (do (set! keyword-case-effects (inc keyword-case-effects)) :ns/b) (:a :ns/b) 17 :b 19 23)").unwrap();
        assert_eq!(number(&mut session, &value), num(17.0));
        session.collect().unwrap();
        let value = session.eval("keyword-case-effects").unwrap();
        assert_eq!(number(&mut session, &value), num(1.0));
        for selector in ["nil", "false", "17", "\"ns/b\"", "'ns/b"] {
            let value = session
                .eval(&format!("(case {selector} (:a :ns/b) 17 :b 19 23)"))
                .unwrap();
            assert_eq!(number(&mut session, &value), num(23.0));
        }
        let value = session
            .eval(
                "(with-redefs [suss.core/= (fn [a b] (throw :bad))] (case :ns/b (:a :ns/b) 17 23))",
            )
            .unwrap();
        assert_eq!(number(&mut session, &value), num(17.0));
        let value = session
            .eval("(with-redefs [suss.core/keyword? (fn [x] false)] (case :ns/b (:a :ns/b) 17 23))")
            .unwrap();
        assert_eq!(number(&mut session, &value), num(23.0));
        let value = session.eval("(with-redefs [suss.core/keyword? (fn [x] (throw :bad))] (case (do (set! keyword-case-effects 7) :a) 23))").unwrap();
        assert_eq!(number(&mut session, &value), num(23.0));
        assert!(session.eval("(case :a (:a :b) 17 :a 19 23)").is_err());
        let values = (0..9)
            .map(|i| format!(":k{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let value = session
            .eval(&format!("(case :k8 ({values}) 17 23)"))
            .unwrap();
        assert_eq!(number(&mut session, &value), num(17.0));
    }
}

use suss_test_support::compilation_fuel;

#[test]
fn generic_case_many_mixed_constants_keep_order_selector_once_and_duplicate_guards() {
    use suss_cli::{portable_macros::CompiledMacros, portable_macro_data::FormBridge,
                   portable_session::SessionError};
    use suss_reader::forms::{Kind, read_forms};
    // The old bootstrap test assumed sequential public equality for every
    // literal. Actual JVM case invokes it only in a matching collision bucket.
    let primary: serde_json::Value = serde_json::from_str(include_str!(
        "../../../results/m12-case-budget/legacy-case-primary.json")).unwrap();
    for mut caller in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let caller_fuel = caller.options().fuel_per_operation;
        let mut macros = CompiledMacros::new().unwrap();
        macros.set_operation_fuel(compilation_fuel::COMPILATION_FUEL);
        caller.eval("(def large-case-original-eq suss.core/=) (def large-case-order []) (def large-case-selector 0) (def large-case-arms 0)").unwrap();
        let bridge = FormBridge::new(&mut caller).unwrap();
        for row in primary["mixed"].as_array().unwrap() {
            let selector = row["selector"].as_str().unwrap();
            let expected = read_forms(row["expected"].as_str().unwrap()).unwrap().remove(0);
            let Kind::Vector(expected) = &expected.kind else { panic!("primary snapshot") };
            caller.eval("(set! large-case-order []) (set! large-case-selector 0) (set! large-case-arms 0)").unwrap();
            let source = format!(r#"
              (with-redefs [suss.core/=
                (fn [left right]
                  (do (set! large-case-order (conj large-case-order [left right]))
                      (large-case-original-eq left right)))]
                (case (do (set! large-case-selector (inc large-case-selector)) {selector})
                  (false nil 0 1 2 :hit "seven" true :late)
                    (do (set! large-case-arms (+ (* large-case-arms 10) 1)) 17)
                  :other
                    (do (set! large-case-arms (+ (* large-case-arms 10) 2)) 19)
                  (3 "tail")
                    (do (set! large-case-arms (+ (* large-case-arms 10) 3)) 21)
                  (do (set! large-case-arms (+ (* large-case-arms 10) 4)) 23)))
            "#);
            let value = caller.eval_with_macros(&source, &mut macros).unwrap();
            assert_eq!(bridge.read(&mut caller, &value, 0..1).unwrap().kind, expected[0].kind);
            caller.collect().unwrap();
            let snapshot = caller.eval("[large-case-selector large-case-arms large-case-order]").unwrap();
            let snapshot = bridge.read(&mut caller, &snapshot, 0..1).unwrap();
            let Kind::Vector(fields) = &snapshot.kind else { panic!("actual observations") };
            assert_eq!(fields[0].kind, expected[1].kind, "selector once");
            assert_eq!(fields[1].kind, expected[2].kind, "only selected arm");
            let Kind::Vector(order) = &fields[2].kind else { panic!("actual order") };
            let Kind::Vector(expected_order) = &expected[3].kind else { panic!("primary order") };
            assert_eq!(order.len(), expected_order.len());
            for (pair, expected_pair) in order.iter().zip(expected_order) {
                let Kind::Vector(pair) = &pair.kind else { panic!("comparison pair") };
                let Kind::Vector(expected_pair) = &expected_pair.kind else { panic!("primary pair") };
                assert_eq!(pair.len(), 2);
                for (actual, expected) in pair.iter().zip(expected_pair) {
                    assert_eq!(actual.kind, expected.kind, "actual JVM collision callback order");
                }
            }
        }
        for (index, duplicate) in [
            "(case :late (false nil 0 1 2 :hit \"seven\" true :late) 17 :late 19 23)",
            "(case :missing (false nil 0 1 2 :hit \"seven\" true :late) 17 nil 19 23)",
            // Clojure: long 0 and double -0.0 are distinct constants, so repeat 0.
            "(case 0 (false nil 0 1 2 :hit \"seven\" true 0) 17 23)",
        ].into_iter().enumerate() {
            let source = format!("(def large-case-ghost 99) {duplicate}");
            let before = caller.stats();
            let SessionError::Compile(error) = caller.eval_with_macros(&source, &mut macros).unwrap_err()
                else { panic!("located duplicate error") };
            let message: String = serde_json::from_str(primary["duplicate_messages"][index].as_str().unwrap()).unwrap();
            let span = source.find("(case").unwrap()..source.len();
            assert_eq!(error.span, span);
            // The primary fixture records the JVM root cause; the native
            // compiler retains its stage and exact source location around it.
            let expected = format!(
                "Compiled macro expansion failed during compiled macro invocation: {message}"
            );
            assert_eq!(error.message, expected);
            assert_eq!(error.to_string(), format!("{expected} at bytes {span:?}"));
            assert_eq!(caller.stats(), before);
            assert!(caller.eval("large-case-ghost").unwrap_err().to_string().contains("Unresolved"));
        }
        assert_eq!(caller.options().fuel_per_operation, caller_fuel);
    }
}

#[test]
fn genuine_collision_equality_throw_retains_prefix_and_restores_live_binding() {
    use suss_cli::{portable_macros::CompiledMacros, portable_macro_data::FormBridge,
                   portable_session::SessionError};
    use suss_reader::forms::{Kind, read_forms};
    for mut caller in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let caller_fuel = caller.options().fuel_per_operation;
        let mut macros = CompiledMacros::new().unwrap();
        macros.set_operation_fuel(compilation_fuel::COMPILATION_FUEL);
        caller.eval("(def late-case-original-eq suss.core/=) (def late-case-order []) (def late-case-selector 0) (def late-case-arms 0)").unwrap();
        let source = r#"
          (with-redefs [suss.core/=
            (fn [left right]
              (do (set! late-case-order (conj late-case-order left))
                  (if (late-case-original-eq left 0) (throw (ex-info "late equality" {:value 91}))
                      (late-case-original-eq left right))))]
            (case (do (set! late-case-selector (inc late-case-selector)) 0)
              (false nil 0 1 2 :hit "seven" true :late)
                (do (set! late-case-arms 1) 17)
              :other (do (set! late-case-arms 2) 19)
              (do (set! late-case-arms 3) 23)))
        "#;
        let SessionError::Language(payload) = caller.eval_with_macros(source, &mut macros).unwrap_err()
            else { panic!("actual late equality callback must throw") };
        caller.collect().unwrap();
        let bridge = FormBridge::new(&mut caller).unwrap();
        let primary: serde_json::Value = serde_json::from_str(include_str!(
            "../../../results/m12-case-budget/legacy-case-primary.json")).unwrap();
        let expected = read_forms(primary["collision"].as_str().unwrap()).unwrap().remove(0);
        let Kind::Vector(expected) = &expected.kind else { panic!("primary collision snapshot") };
        let Kind::Vector(thrown) = &expected[0].kind else { panic!("primary exception") };
        let accessor = caller.eval("suss.core/ex-message").unwrap();
        let message = caller.invoke(&accessor, &[&payload]).unwrap();
        assert_eq!(bridge.read(&mut caller, &message, 0..1).unwrap().kind, thrown[1].kind);
        let accessor = caller.eval("suss.core/ex-data").unwrap();
        let data = caller.invoke(&accessor, &[&payload]).unwrap();
        let data = bridge.read(&mut caller, &data, 0..1).unwrap();
        let Kind::Map(actual) = &data.kind else { panic!("retained exception data") };
        let Kind::Map(expected_data) = &thrown[2].kind else { panic!("primary exception data") };
        assert_eq!(actual.len(), expected_data.len());
        for (actual, expected) in actual.iter().zip(expected_data) { assert_eq!(actual.kind, expected.kind); }
        let snapshot = caller.eval("[late-case-selector late-case-arms late-case-order (identical? late-case-original-eq suss.core/=)]").unwrap();
        let snapshot = bridge.read(&mut caller, &snapshot, 0..1).unwrap();
        let Kind::Vector(fields) = &snapshot.kind else { panic!("actual observations") };
        assert_eq!(fields[0].kind, expected[1].kind);
        assert_eq!(fields[1].kind, expected[2].kind);
        assert_eq!(fields[3].kind, expected[4].kind);

        // Span/reader metadata are not part of comparison effects; retain all values/order.
        let Kind::Vector(order) = &fields[2].kind else { panic!("actual prefix") };
        let Kind::Vector(expected) = &expected[3].kind else { panic!("primary callback prefix") };
        assert_eq!(order.len(), expected.len());
        for (actual, expected) in order.iter().zip(expected.iter()) { assert_eq!(actual.kind, expected.kind); }
        let value = caller.eval_with_macros("(case :late (false nil 0 1 2 :hit \"seven\" true :late) 42 0)", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &value), num(42.0));
        assert_eq!(caller.options().fuel_per_operation, caller_fuel);
    }
}
