use suss_test_support::portable_decode as exact_observations;
use suss_cli::portable_session::{Session, SessionError, SessionValue};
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
fn units(session: &mut Session, value: &SessionValue) -> Vec<u16> {
    session
        .inspect(value, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().as_array(&store)?.unwrap();
            Ok(array
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect())
        })
        .unwrap()
}
/// The message of the language error `source` throws; the session has no
/// core, so the error is caught and its message read from the error struct.
fn thrown(session: &mut Session, source: &str) -> String {
    let error = session
        .eval(&format!("(try {source} (catch :default e e))"))
        .unwrap();
    session
        .inspect(&error, |mut store, value| {
            let error = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            let message = error.field(&mut store, 1)?;
            let message = message.unwrap_anyref().unwrap().as_array(&store)?.unwrap();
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
fn persistent_session_arithmetic_checks_live_cells_and_evaluates_operands_once() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def counter 0) (def next (fn [] (def counter (+ counter 1))))")
        .unwrap();
    assert_eq!(
        eval_number(&mut session, "(+ (next) (* (next) 10) (next))"),
        num(24.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(3.0));
    session
        .eval("(def value 3) (def read (fn [] (+ value 1)))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(read)"), num(4.0));
    session.eval("(def value \"4\")").unwrap();
    assert_eq!(thrown(&mut session, "(read)"), "+ requires number operands");
    assert_eq!(
        thrown(&mut session, "((fn [x] (* x 3)) \"2\")"),
        "* requires number operands"
    );
    assert_eq!(thrown(&mut session, "(- nil)"), "- requires number operands");
    session.eval("(def old 7) (def object (fn [] 1))").unwrap();
    let error = session
        .eval("(def old (do (next) (+ object 1)))")
        .unwrap_err();
    let SessionError::Language(payload) = error else {
        panic!("expected a language exception for a function operand")
    };
    let message = session
        .inspect(&payload, |mut store, value| {
            let object = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            let fields = object.fields(&mut store)?.collect::<Vec<_>>();
            assert_eq!(fields.len(), 5);
            let descriptor = fields[0]
                .unwrap_anyref()
                .unwrap()
                .as_struct(&store)?
                .unwrap();
            // Operand rejections are plain language Errors (#286).
            assert_eq!(descriptor.field(&mut store, 0)?.unwrap_i64(), 7);
            let message = fields[1]
                .unwrap_anyref()
                .unwrap()
                .as_array(&store)?
                .unwrap();
            Ok(message
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>())
        })
        .unwrap();
    assert_eq!(
        String::from_utf16(&message).unwrap(),
        "+ requires number operands"
    );
    assert_eq!(eval_number(&mut session, "old"), num(7.0));
    assert_eq!(eval_number(&mut session, "counter"), num(4.0));
}

#[test]
fn session_lifecycle_numeric_memory_has_bounded_high_water_capacity_and_reset() {
    let mut session = Session::new().unwrap();
    let initial = session.stats().numeric_memory_capacity;
    let text = format!("0.{}1", "0".repeat(40000));
    session.eval(&format!("(def text {text:?})")).unwrap();
    assert_eq!(eval_number(&mut session, "(suss.bootstrap/f64-coerce text)"), Number::Double(0.0f64.to_bits()));
    let capacity = session.stats().numeric_memory_capacity;
    assert!(capacity > initial);
    for _ in 0..20 {
        assert_eq!(eval_number(&mut session, "(suss.bootstrap/f64-coerce text)"), Number::Double(0.0f64.to_bits()));
    }
    session.collect().unwrap();
    assert_eq!(session.stats().numeric_memory_capacity, capacity);
    let value = session.eval("text").unwrap();
    assert_eq!(
        units(&mut session, &value),
        text.encode_utf16().collect::<Vec<_>>()
    );
    session.set_operation_fuel(500);
    assert!(matches!(
        session.eval("(suss.bootstrap/f64-coerce text)"),
        Err(SessionError::Trap(_))
    ));
    session.set_operation_fuel(100000);
    let output = session.eval("(suss.bootstrap/value-add 42 \"\")").unwrap();
    assert_eq!(units(&mut session, &output), [52, 50]);
    session.reset().unwrap();
    assert_eq!(session.stats().numeric_memory_capacity, initial);
    assert_eq!(session.stats().external_value_handles, 0);
}

#[test]
fn persistent_session_unary_arithmetic_returns_numbers_and_rejects_other_operands() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def effect 0) (def f (let [x 7] (fn [] x))) (def identity (fn [x] (* (+ x))))")
        .unwrap();
    assert_eq!(
        thrown(&mut session, "(+ (do (def effect 1) (* f)))"),
        "* requires number operands"
    );
    assert_eq!(eval_number(&mut session, "effect"), num(1.0));
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(f)"), num(7.0));
    for (source, expected) in [("(identity 7)", 7.0), ("(identity -0.0)", -0.0)] {
        assert_eq!(eval_number(&mut session, source), num(expected), "{source}");
    }
    for source in ["(identity nil)", "(+ (if false 1 nil))", "(let [f *] (f nil))"] {
        let value = session.eval(source).unwrap();
        let tag = session.inspect(&value, |mut store, value| sentinel_tag(&mut store, &value)).unwrap();
        assert_eq!(tag, Some(0), "{source}");
    }
    assert_eq!(thrown(&mut session, "(+ (identity nil) 1)"), "+ requires number operands");
    for source in [
        "(identity false)",
        "(identity true)",
        "(identity \"\\uD800😀\")",
    ] {
        assert_eq!(thrown(&mut session, source), "+ requires number operands", "{source}");
    }
}
#[test]
fn persistent_session_initializers_execute_once_and_defonce_skips_effects() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def counter 1) (def next (fn [] (def counter 2))) (def value (next))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "counter"), num(2.0));
    session.eval("(def counter 9)").unwrap();
    session.eval("(+ 20 22)").unwrap();
    session.eval("(defonce value (next))").unwrap();
    assert_eq!(eval_number(&mut session, "counter"), num(9.0));
    assert_eq!(eval_number(&mut session, "value"), num(2.0));
}

#[test]
fn persistent_session_old_closures_and_owned_values_survive_rebinding_and_gc() {
    let mut session = Session::new().unwrap();
    session.eval("(def f (let [x 1] (fn [y] x)))").unwrap();
    let old = session.eval("f").unwrap();
    let string = session.eval("\"\\uD800😀\"").unwrap();
    let arg = session.eval("7").unwrap();
    session.eval("(def f (fn [y] 10))").unwrap();
    for _ in 0..20 {
        session.eval("123").unwrap();
    }
    session.collect().unwrap();
    let result = session.invoke(&old, &[&arg]).unwrap();
    assert_eq!(number(&mut session, &result), num(1.0));
    assert_eq!(eval_number(&mut session, "(f 7)"), num(10.0));
    let units = session
        .inspect(&string, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().as_array(&store)?.unwrap();
            Ok(array
                .elems(&mut store)?
                .map(|v| v.unwrap_i32() as u16)
                .collect::<Vec<_>>())
        })
        .unwrap();
    assert_eq!(units, [0xd800, 0xd83d, 0xde00]);
}
#[test]
fn persistent_session_compile_failure_is_atomic_and_language_failure_recovers() {
    let mut session = Session::new().unwrap();
    session.eval("(def old 7) (def effect 1)").unwrap();
    let before = session.stats();
    assert!(matches!(
        session.eval("(def ghost 8) unresolved"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(session.stats(), before);
    assert!(matches!(
        session.eval("ghost"),
        Err(SessionError::Compile(_))
    ));
    let error = session
        .eval("(def old (do (def effect 9) (1)))")
        .unwrap_err();
    let SessionError::Language(payload) = error else {
        panic!("expected language exception")
    };
    session.collect().unwrap();
    let descriptor = session
        .inspect(&payload, |mut store, value| {
            let exception = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            let fields = exception.fields(&mut store)?.collect::<Vec<_>>();
            assert_eq!(fields.len(), 5);
            let descriptor = fields[0]
                .unwrap_anyref()
                .unwrap()
                .as_struct(&store)?
                .unwrap();
            Ok(descriptor.field(&mut store, 0)?.unwrap_i64())
        })
        .unwrap();
    assert_eq!(descriptor, 3);
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "old"), num(7.0));
    assert_eq!(eval_number(&mut session, "effect"), num(9.0));
}

#[test]
fn session_lifecycle_reset_rejects_old_values_and_distinguishes_code_from_roots() {
    let mut session = Session::new().unwrap();
    let base_code = session.stats().base_runtime_artifact_bytes;
    assert!(base_code > 0);
    let bootstrap_cells = session.stats().binding_cells;
    let bindings = suss_compile::portable::core_bindings::compile(
        suss_compile::portable::resolve::Phase::Runtime,
    ).unwrap();
    assert_eq!(bootstrap_cells, bindings.cells.len());
    let value = session.eval("(def old 7) old").unwrap();
    let clone = value.clone();
    assert_eq!(session.stats().external_value_handles, 2);
    drop(clone);
    assert_eq!(session.stats().external_value_handles, 1);
    let before = session.stats();
    assert_eq!(before.base_runtime_artifact_bytes, base_code);
    assert!(before.resident_artifact_bytes > 0);
    session.collect().unwrap();
    assert_eq!(
        session.stats().resident_fragments,
        before.resident_fragments
    );
    session.reset().unwrap();
    assert_eq!(session.stats().resident_fragments, 0);
    assert_eq!(session.stats().resident_artifact_bytes, 0);
    assert_eq!(session.stats().base_runtime_artifact_bytes, base_code);
    assert_eq!(session.stats().binding_cells, bootstrap_cells);
    assert_eq!(session.stats().external_value_handles, 0);
    assert!(matches!(
        session.inspect(&value, |_, _| Ok(())),
        Err(SessionError::ForeignValue)
    ));
    assert!(matches!(session.eval("old"), Err(SessionError::Compile(_))));
    assert_eq!(eval_number(&mut session, "42"), num(42.0));
}

fn sources() -> (tempfile::TempDir, Session) {
    let root = tempfile::tempdir().unwrap();
    let session = Session::with_options(suss_cli::portable_session::SessionOptions {
        source_paths: vec![root.path().into()],
        ..Default::default()
    })
    .unwrap();
    (root, session)
}

#[test]
fn persistent_session_input_dependencies_compile_atomically_and_initialize_once() {
    let (root, mut session) = sources();
    std::fs::write(
        root.path().join("dependency.sus"),
        "(ns dependency) (def value 1)",
    )
    .unwrap();
    let before = session.stats();
    assert!(matches!(
        session.eval("(ns app (:require [dependency :as d])) (def ghost unresolved)"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(session.stats(), before);
    assert_eq!(session.current_namespace(), "user");
    assert!(matches!(
        session.eval("dependency/value"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(
        eval_number(
            &mut session,
            "(ns app (:require [dependency :as d])) (def value d/value) value"
        ),
        num(1.0)
    );
    assert_eq!(session.current_namespace(), "app");
    assert_eq!(session.stats().loaded_modules, 1);
    std::fs::write(root.path().join("dependency.sus"), "no longer valid source").unwrap();
    assert_eq!(
        eval_number(
            &mut session,
            "(ns app (:require [dependency :as d])) d/value"
        ),
        num(1.0)
    );
    assert_eq!(eval_number(&mut session, "value"), num(1.0));
    assert_eq!(session.stats().loaded_modules, 1);
}

#[test]
fn persistent_session_failed_module_retries_without_replaying_successful_dependencies() {
    let (root, mut session) = sources();
    std::fs::write(
        root.path().join("dependency.sus"),
        "(ns dependency) (def value 1)",
    )
    .unwrap();
    std::fs::write(
        root.path().join("app.sus"),
        "(ns app (:require dependency)) (def value 2) (def value (1))",
    )
    .unwrap();
    assert!(matches!(
        session.load_namespace("app"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(session.current_namespace(), "user");
    assert_eq!(session.stats().loaded_modules, 1);
    assert_eq!(eval_number(&mut session, "app/value"), num(2.0));
    std::fs::write(root.path().join("dependency.sus"), "must never replay this").unwrap();
    std::fs::write(
        root.path().join("app.sus"),
        "(ns app (:require dependency)) (def value 3) value",
    )
    .unwrap();
    let value = session.load_namespace("app").unwrap().unwrap();
    assert_eq!(number(&mut session, &value), num(3.0));
    assert_eq!(session.current_namespace(), "user");
    assert_eq!(session.stats().loaded_modules, 2);
    assert!(session.load_namespace("app").unwrap().is_none());
}

#[test]
fn persistent_session_catalog_scopes_cannot_skip_loading_and_core_alias_is_canonical() {
    let (_, mut session) = sources();
    session.enter_namespace("missing").unwrap();
    let error = session.eval("(ns app (:require missing))").unwrap_err();
    let SessionError::Module(error) = error else {
        panic!("expected missing source")
    };
    assert!(error.message.contains("No source"));
    assert_eq!(error.source_path, None);
    assert_eq!(&"(ns app (:require missing))"[error.span], "missing");
    assert_eq!(session.current_namespace(), "missing");
    assert_eq!(
        eval_number(
            &mut session,
            "(ns app (:require [cljs.core :as core])) (core/+ 1 2)"
        ),
        num(3.0)
    );
    assert_eq!(session.stats().loaded_modules, 0);
    // A successful ns supplies the identity, without loading a file.
    session.eval("(ns missing) (def answer 42)").unwrap();
    assert_eq!(
        eval_number(&mut session, "(ns app (:require [missing :as m])) m/answer"),
        num(42.0)
    );
    assert!(session.load_namespace("missing").unwrap().is_none());
    assert_eq!(session.stats().loaded_modules, 0);
}

#[test]
fn persistent_session_foreign_values_are_rejected_before_runtime_use() {
    let mut left = Session::new().unwrap();
    let mut right = Session::new().unwrap();
    let function = left.eval("(fn [x] x)").unwrap();
    let foreign = right.eval("7").unwrap();
    let before = left.stats();
    assert!(matches!(
        left.invoke(&function, &[&foreign]),
        Err(SessionError::ForeignValue)
    ));
    assert_eq!(left.stats(), before);
    assert!(matches!(
        right.invoke(&function, &[]),
        Err(SessionError::ForeignValue)
    ));
}

#[test]
fn session_lifecycle_fuel_trap_is_distinct_and_the_next_input_recovers() {
    let mut session = Session::new().unwrap();
    session.eval("(def spin (fn [] (spin)))").unwrap();
    session.set_operation_fuel(500);
    let SessionError::Trap(error) = session.eval("(spin)").unwrap_err() else {
        panic!("expected fuel trap")
    };
    assert_eq!(
        error.downcast_ref::<wasmtime::Trap>(),
        Some(&wasmtime::Trap::OutOfFuel)
    );
    session.set_operation_fuel(10_000);
    assert_eq!(eval_number(&mut session, "42"), num(42.0));
    assert_eq!(session.stats().external_value_handles, 0);
}

#[test]
fn persistent_session_diamond_effects_follow_reverse_require_order() {
    let (root, mut session) = sources();
    for (name, source) in [
        (
            "shared",
            "(ns shared) (def value 0) (def record (fn [x] (def value x)))",
        ),
        (
            "right",
            "(ns right (:require [shared :as s])) (def value (s/record 3))",
        ),
        (
            "left",
            "(ns left (:require [shared :as s])) (def value (s/record 2))",
        ),
    ] {
        std::fs::write(root.path().join(format!("{name}.sus")), source).unwrap();
    }
    assert_eq!(
        eval_number(
            &mut session,
            "(ns app (:require right left [shared :as s])) s/value"
        ),
        num(2.0)
    );
    assert_eq!(session.stats().loaded_modules, 3);
    assert_eq!(session.stats().resident_fragments, 4);
    assert_eq!(eval_number(&mut session, "s/value"), num(2.0));
}

#[test]
fn persistent_session_nil_and_false_are_initialized_defonce_bindings() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def touched 7) (defonce held nil) (defonce other false)")
        .unwrap();
    session
        .eval("(defonce held (def touched 9)) (defonce other (def touched 10))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "touched"), num(7.0));
    for (source, expected) in [("held", 0), ("other", 2)] {
        let value = session.eval(source).unwrap();
        let tag = session
            .inspect(&value, |mut store, value| {
                Ok(sentinel_tag(&mut store, &value)?.unwrap() as i32)
            })
            .unwrap();
        assert_eq!(tag, expected);
    }
}

#[test]
fn persistent_session_arithmetic_function_values_use_universal_invocation() {
    let mut session = Session::new().unwrap();
    let ratio = session.eval("(let [f /] (f 4))").unwrap();
    session.collect().unwrap();
    let mut decoder = exact_observations::Decoder::capture_numeric(&mut session,10000).unwrap();
    assert_eq!(decoder.decode_session(&mut session,&ratio).unwrap(),
        exact_observations::Observation::Ratio("1".into(),"4".into()));
    for (source, expected) in [
        ("(let [f +] (f))", 0.0),
        ("(let [f *] (f))", 1.0),
        ("(let [f +] (f 1 2))", 3.0),
        ("(let [f *] (f 2 3 4))", 24.0),
        ("(let [f -] (f 0))", 0.0),
        ("((if false + *) 2 3)", 6.0),
    ] {
        assert_eq!(
            eval_number(&mut session, source),
            num(expected),
            "{source}"
        );
    }
    for (source, message) in [
        ("(let [f *] (f \"2\" 3 4))", "* requires number operands"),
        ("(let [f -] (f nil))", "- requires number operands"),
        ("(let [f /] (f \"4\"))", "/ requires number operands"),
        ("((if false + *) \"2\" 3)", "* requires number operands"),
        ("((let [f +] (f (fn [] 42))))", "+ requires number operands"),
        ("((fn [f x] (f x 3)) + \"2\")", "+ requires number operands"),
    ] {
        assert_eq!(thrown(&mut session, source), message, "{source}");
    }
    let subtract = session.eval("-").unwrap();
    assert!(matches!(
        session.invoke(&subtract, &[]),
        Err(SessionError::Language(_))
    ));
    assert_eq!(eval_number(&mut session, "(+ 40 2)"), num(42.0));
}

#[test]
fn persistent_session_arithmetic_values_share_cells_and_keep_old_functions() {
    let mut session = Session::new().unwrap();
    let original = session.eval("+").unwrap();
    let root = session
        .inspect(&original, |mut store, value| {
            value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
        })
        .unwrap();
    for source in ["+", "cljs.core/+", "suss.core/+"] {
        let alias = session.eval(source).unwrap();
        assert!(
            session
                .inspect(&alias, |store, value| wasmtime::Rooted::ref_eq(
                    &store,
                    &root,
                    value.unwrap_anyref().unwrap()
                ))
                .unwrap(),
            "{source}"
        );
    }
    session
        .eval("(def captured (let [f +] (fn [x y] (f x y))))")
        .unwrap();
    session.enter_namespace("suss.core").unwrap();
    session.eval("(def + (fn [x y] (- x y)))").unwrap();
    let replacement = session.eval("cljs.core/+").unwrap();
    assert!(
        !session
            .inspect(&replacement, |store, value| wasmtime::Rooted::ref_eq(
                &store,
                &root,
                value.unwrap_anyref().unwrap()
            ))
            .unwrap()
    );
    session.enter_namespace("user").unwrap();
    let one = session.eval("1").unwrap();
    let two = session.eval("2").unwrap();
    session.collect().unwrap();
    let result = session.invoke(&original, &[&one, &two]).unwrap();
    assert_eq!(number(&mut session, &result), num(3.0));
    let result = session.invoke(&replacement, &[&one, &two]).unwrap();
    assert_eq!(number(&mut session, &result), num(-1.0));
    assert_eq!(
        eval_number(&mut session, "(captured 1 2)"),
        num(3.0)
    );
    assert_eq!(
        eval_number(&mut session, "(let [f +] (f 1 2))"),
        num(-1.0)
    );
    let before = session.stats();
    assert!(matches!(
        session.eval("(let [f +] missing)"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(session.stats(), before);
}

#[test]
fn persistent_session_arithmetic_values_evaluate_callee_and_arguments_once() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def counter 0) (def next (fn [] (def counter (+ counter 1)) counter))")
        .unwrap();
    assert_eq!(
        eval_number(&mut session, "((do (next) +) (next) (next))"),
        num(5.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(3.0));
    assert_eq!(
        eval_number(&mut session, "(let [f *] (f (next) (next)))"),
        num(20.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(5.0));
}

#[test]
fn persistent_session_loop_and_function_recur_replace_bindings_in_parallel() {
    let mut session = Session::new().unwrap();
    for (source, expected) in [
        (
            "(loop [flag true x 1 y 2] (if flag (recur false y x) (- x y)))",
            1.0,
        ),
        ("(loop [x 1 y (+ x 2)] y)", 3.0),
        ("(loop [flag true x nil] (if flag (recur false 9) x))", 9.0),
        (
            "((fn [flag x y] (if flag (recur false y x) (- x y))) true 1 2)",
            1.0,
        ),
        ("(loop [] 42)", 42.0),
    ] {
        assert_eq!(
            eval_number(&mut session, source),
            num(expected),
            "{source}"
        );
    }
    let value = session
        .eval("((fn [flag x] (if flag (recur false \"42\") x)) true nil)")
        .unwrap();
    assert_eq!(units(&mut session, &value), vec![52, 50]);
}

#[test]
fn recurrence_preserves_old_iteration_captures_effect_order_and_dynamic_types() {
    let mut session = Session::new().unwrap();
    assert_eq!(
        eval_number(
            &mut session,
            "(loop [flag true x 1 f nil] (if flag (recur false 2 (fn [] x)) (f)))"
        ),
        num(1.0)
    );
    assert_eq!(
        eval_number(
            &mut session,
            "(let [outer 10] ((fn [flag x] (if flag (recur false 2) (+ outer x))) true 1))"
        ),
        num(12.0)
    );
    assert_eq!(
        eval_number(
            &mut session,
            "(loop [x 2] ((fn [flag y] (if flag (recur false (+ y 1)) y)) true x))"
        ),
        num(3.0)
    );
    assert_eq!(
        thrown(
            &mut session,
            "(loop [flag true x 100] (if flag (recur false \"2\") (+ x 1)))"
        ),
        "+ requires number operands"
    );
    session
        .eval("(def counter 0) (def next (fn [] (def counter (+ counter 1))))")
        .unwrap();
    assert_eq!(
        eval_number(
            &mut session,
            "(loop [flag true x 0 y 0] (if flag (recur false (next) (next)) (+ (* x 10) y)))"
        ),
        num(12.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(2.0));
    let saved = session
        .eval("(loop [flag true x 1] (if flag (recur false (fn [] x)) x))")
        .unwrap();
    session.collect().unwrap();
    let result = session.invoke(&saved, &[]).unwrap();
    assert_eq!(number(&mut session, &result), num(1.0));
}

#[test]
fn recurrence_fuel_traps_and_compile_errors_leave_the_session_usable() {
    let mut session = Session::new().unwrap();
    session.eval("(def old 7)").unwrap();
    let before = session.stats();
    assert!(matches!(
        session.eval("(def old (loop [x 1] (+ (recur 2) x)))"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(session.stats(), before);
    session.set_operation_fuel(500);
    assert!(matches!(
        session.eval("(loop [] (if true (recur) (recur)))"),
        Err(SessionError::Trap(_))
    ));
    session.set_operation_fuel(100_000);
    assert_eq!(eval_number(&mut session, "(+ old 1)"), num(8.0));
    session.set_operation_fuel(500);
    assert!(matches!(
        session.eval("((fn [] (recur)))"),
        Err(SessionError::Trap(_))
    ));
    session.set_operation_fuel(100_000);
    assert_eq!(eval_number(&mut session, "old"), num(7.0));
}

#[test]
fn persistent_session_named_and_multiple_fixed_signatures_preserve_captures_and_recur() {
    let mut session = Session::new().unwrap();
    for (source, expected) in [
        ("((fn ([] 42) ([x] x)))", 42.0f64),
        ("((fn ([] 42) ([x] x)) 7)", 7.0),
        ("((fn ([x] x) ([x y] (- x y))) 9 2)", 7.0),
        (
            "(let [outer 10] ((fn ([] outer) ([x] (+ outer x))) 2))",
            12.0,
        ),
        (
            "((fn ([flag x] (if flag (recur false (+ x 1)) x)) ([x] x)) true 2)",
            3.0,
        ),
        ("(((fn ([] (fn [] 7)) ([x] (fn [] x))) 9))", 9.0),
        ("((fn identity-local [x] x) 7)", 7.0),
        (
            "((fn local-loop [flag x] (if flag (recur false (+ x 1)) x)) true 2)",
            3.0,
        ),
        (
            "((fn again [flag x] (if flag (again false (+ x 1)) x)) true 2)",
            3.0,
        ),
        (
            "((fn self [flag] (if flag ((fn [f] (f false)) self) 42)) true)",
            42.0,
        ),
        (
            "((fn again ([x] x) ([flag x] (if flag (again (+ x 1)) x))) true 2)",
            3.0,
        ),
    ] {
        assert_eq!(
            eval_number(&mut session, source),
            num(expected),
            "{source}"
        );
    }
}

#[test]
fn named_function_identity_and_multiple_dispatch_survive_gc_and_rebinding() {
    let mut session = Session::new().unwrap();
    let self_function = session.eval("(fn self [] self)").unwrap();
    let root = session
        .inspect(&self_function, |store, value| {
            value.unwrap_anyref().unwrap().to_owned_rooted(store)
        })
        .unwrap();
    session.collect().unwrap();
    let returned = session.invoke(&self_function, &[]).unwrap();
    assert!(
        session
            .inspect(&returned, |store, value| wasmtime::Rooted::ref_eq(
                &store,
                &root,
                value.unwrap_anyref().unwrap()
            ))
            .unwrap()
    );
    let outer = session.eval("(fn self [] (fn [] self))").unwrap();
    let outer_root = session
        .inspect(&outer, |store, value| {
            value.unwrap_anyref().unwrap().to_owned_rooted(store)
        })
        .unwrap();
    let nested = session.invoke(&outer, &[]).unwrap();
    session.collect().unwrap();
    let returned_outer = session.invoke(&nested, &[]).unwrap();
    assert!(
        session
            .inspect(&returned_outer, |store, value| wasmtime::Rooted::ref_eq(
                &store,
                &outer_root,
                value.unwrap_anyref().unwrap()
            ))
            .unwrap()
    );
    let original = session.eval("(def dispatch (let [outside 10] (fn local ([x] (+ x outside)) ([flag x] (if flag (local (+ x 1)) x)))))").unwrap();
    session.eval("(def dispatch (fn [x] 99))").unwrap();
    session.collect().unwrap();
    let flag = session.eval("true").unwrap();
    let two = session.eval("2").unwrap();
    let result = session.invoke(&original, &[&flag, &two]).unwrap();
    assert_eq!(number(&mut session, &result), num(13.0));
    assert_eq!(eval_number(&mut session, "(dispatch 2)"), num(99.0));
    for (source, expected) in [
        ("((fn ([x] 1) ([x] 2)) 0)", 2.0f64),
        ("((fn local ([x] 1) ([x] 2)) 0)", 2.0),
        ("(let [f (fn ([x] 1) ([x] 2))] (f 0))", 2.0),
        ("((fn self [self] self) 7)", 7.0),
    ] {
        assert_eq!(eval_number(&mut session, source), num(expected));
    }
}

#[test]
fn multiple_fixed_arity_gaps_throw_before_body_effects_after_ordered_arguments() {
    let mut session = Session::new().unwrap();
    session.eval("(def counter 0) (def next (fn [] (def counter (+ counter 1)))) (def dispatch (fn ([x] (do (def counter (+ counter 100)) x)) ([x y z] (+ x y z))))").unwrap();
    let error = session
        .eval("((do (next) dispatch) (next) (next))")
        .unwrap_err();
    let SessionError::Language(payload) = error else {
        panic!("expected typed arity gap")
    };
    let message = session
        .inspect(&payload, |mut store, value| {
            let object = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            let descriptor = object
                .field(&mut store, 0)?
                .unwrap_anyref()
                .unwrap()
                .as_struct(&store)?
                .unwrap();
            assert_eq!(descriptor.field(&mut store, 0)?.unwrap_i64(), 1);
            let text = object
                .field(&mut store, 1)?
                .unwrap_anyref()
                .unwrap()
                .as_array(&store)?
                .unwrap();
            Ok(text
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>())
        })
        .unwrap();
    assert_eq!(String::from_utf16(&message).unwrap(), "Wrong number of args (2) passed to: user/dispatch");
    assert_eq!(eval_number(&mut session, "counter"), num(3.0));
    assert_eq!(
        eval_number(&mut session, "(dispatch (next))"),
        num(4.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(104.0));
    for source in ["(dispatch)", "(dispatch 1 2)", "(dispatch 1 2 3 4)"] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
    }
    assert_eq!(
        eval_number(&mut session, "(dispatch 1 2 3)"),
        num(6.0)
    );
}
#[test]
fn nominal_same_layout_types_keep_distinct_identity_through_aliases_and_gc() {
    let mut session = Session::new().unwrap();
    session.eval("(deftype NominalA [value]) (deftype NominalB [value]) (def a (NominalA. 7)) (def b (NominalB. 7))").unwrap();
    session.collect().unwrap();
    for (source, expected) in [
        ("(instance? NominalA a)", 4),
        ("(instance? NominalA b)", 2),
        ("(instance? NominalB b)", 4),
        ("(instance? NominalB a)", 2),
        ("(instance? NominalA nil)", 2),
        ("(let [klass NominalA] (instance? klass a))", 4),
    ] {
        let value = session.eval(source).unwrap();
        let actual = session
            .inspect(&value, |mut store, value| {
                Ok(sentinel_tag(&mut store, &value)?.unwrap())
            })
            .unwrap();
        assert_eq!(actual, expected, "{source}");
    }
}

#[test]
fn nominal_protocol_extensions_update_existing_objects_across_fragments() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol NominalReader (read-value [this])) (deftype NominalRead [value] NominalReader (read-value [this] value)) (deftype NominalLater [value]) (def early (NominalRead. 7)) (def later (NominalLater. 9))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(read-value early)"),
        num(7.0)
    );
    let before = session.eval("(satisfies? NominalReader later)").unwrap();
    let before = session
        .inspect(&before, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(before, 2);
    session
        .eval("(extend-type NominalLater NominalReader (read-value [this] 42))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(read-value later)"),
        num(42.0)
    );
    assert_eq!(
        eval_number(&mut session, "(read-value early)"),
        num(7.0)
    );
    let after = session.eval("(satisfies? NominalReader later)").unwrap();
    let after = session
        .inspect(&after, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(after, 4);
}

fn nominal_bool(session: &mut Session, source: &str) -> u32 {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap()
}

#[test]
fn nominal_constructor_aliases_arrows_redefinitions_and_nil_missing_fields() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol FieldReader (read-field [this])) (deftype Changing [value] FieldReader (read-field [this] value)) (def old-type Changing) (def old-arrow ->Changing) (def old-object (->Changing 7))").unwrap();
    let old_constructor = session.eval("Changing").unwrap();
    let ordinary = session.invoke(&old_constructor, &[]).unwrap();
    session
        .inspect(&ordinary, |mut store, value| {
            assert_eq!(
                sentinel_tag(&mut store, &value)?.unwrap(),
                0
            );
            Ok(())
        })
        .unwrap();
    session.eval("(deftype Changing [value])").unwrap();
    session.collect().unwrap();
    assert_eq!(
        nominal_bool(&mut session, "(instance? Changing old-object)"),
        2
    );
    assert_eq!(
        nominal_bool(&mut session, "(instance? old-type old-object)"),
        4
    );
    assert_eq!(
        nominal_bool(&mut session, "(instance? old-type (old-arrow 11))"),
        2
    );
    assert_eq!(
        nominal_bool(&mut session, "(instance? Changing (->Changing 12))"),
        4
    );
    assert_eq!(
        eval_number(&mut session, "(read-field (new old-type 11 12))"),
        num(11.0)
    );
    assert_eq!(
        eval_number(
            &mut session,
            "(read-field (let [klass old-type] (new klass 13)))"
        ),
        num(13.0)
    );
    let missing = session.eval("(read-field (new old-type))").unwrap();
    session
        .inspect(&missing, |mut store, value| {
            assert_eq!(
                sentinel_tag(&mut store, &value)?.unwrap(),
                0
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(
        eval_number(&mut session, "(if (deftype ExpressionType []) 7 9)"),
        num(7.0)
    );
}

#[test]
fn nominal_protocol_membership_and_method_keys_survive_redeclaration() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol Redeclared (read-redeclared [this])) (deftype InitialRead [value] Redeclared (read-redeclared [this] value)) (def old-object (InitialRead. 7)) (def old-protocol Redeclared) (def old-method read-redeclared)").unwrap();
    session
        .eval("(defprotocol Redeclared (read-redeclared [this]))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(
        nominal_bool(&mut session, "(satisfies? Redeclared old-object)"),
        4
    );
    // The pin's macro follows the resolved syntactic protocol name, not the value alias.
    assert_eq!(
        nominal_bool(&mut session, "(satisfies? old-protocol old-object)"),
        2
    );
    assert_eq!(
        eval_number(&mut session, "(read-redeclared old-object)"),
        num(7.0)
    );
    assert_eq!(
        eval_number(&mut session, "(old-method old-object)"),
        num(7.0)
    );
    session
        .eval("(extend-type InitialRead Redeclared (read-redeclared [this] 42))")
        .unwrap();
    assert_eq!(
        eval_number(&mut session, "(read-redeclared old-object)"),
        num(42.0)
    );
    assert_eq!(
        eval_number(&mut session, "(old-method old-object)"),
        num(42.0)
    );
    // Membership uses the canonical marker before consulting the protocol value.
    session.eval("(def Redeclared nil)").unwrap();
    assert_eq!(
        nominal_bool(&mut session, "(satisfies? Redeclared old-object)"),
        4
    );
    assert!(matches!(
        session.eval("(satisfies? Redeclared 7)"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(eval_number(&mut session, "(+ 20 22)"), num(42.0));
}

#[test]
fn nominal_protocol_multiple_signatures_empty_partial_membership_and_field_captures() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol Compute (compute [this] [this x])) (defprotocol EmptyProtocol) (defprotocol PartialProtocol (one-method [this]) (missing-method [this])) (deftype Computed [value] Compute (compute [this] value) (compute [this x] (+ value x)) EmptyProtocol PartialProtocol (one-method [this] (fn [] value))) (def computed (Computed. 7))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(compute computed)"),
        num(7.0)
    );
    assert_eq!(
        eval_number(&mut session, "(compute computed 11)"),
        num(18.0)
    );
    assert_eq!(
        nominal_bool(&mut session, "(satisfies? EmptyProtocol computed)"),
        4
    );
    assert_eq!(
        nominal_bool(&mut session, "(satisfies? PartialProtocol computed)"),
        4
    );
    let saved = session.eval("(one-method computed)").unwrap();
    session.eval("(deftype Computed [value])").unwrap();
    session.collect().unwrap();
    let result = session.invoke(&saved, &[]).unwrap();
    assert_eq!(number(&mut session, &result), num(7.0));
    assert!(matches!(
        session.eval("(missing-method computed)"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(
        eval_number(&mut session, "(if (defprotocol ExpressionProtocol) 7 9)"),
        num(9.0)
    );
    assert_eq!(
        eval_number(
            &mut session,
            "(if (extend-type Computed ExpressionProtocol) 7 9)"
        ),
        num(7.0)
    );
}

#[test]
fn nominal_method_receiver_fields_and_callable_fields_preserve_recur_and_evaluation_order() {
    let mut session = Session::new().unwrap();
    session.eval("(def counter 0) (defprotocol RecurProtocol (step [this again]) (call-field [this x])) (deftype RecurType [a unused f] RecurProtocol (step [this again] (if again (recur (do (def counter (+ counter 1)) nil) false) (do (def counter (+ counter 10)) (+ a (if (instance? RecurType this) 100 200))))) (call-field [this x] (f x))) (def recur-object (RecurType. 1 2 (fn [x] (+ x 7))))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(step recur-object true)"),
        num(101.0)
    );
    assert_eq!(eval_number(&mut session, "counter"), num(11.0));
    assert_eq!(
        eval_number(&mut session, "(call-field recur-object 11)"),
        num(18.0)
    );
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(step recur-object false)"),
        num(101.0)
    );
}

#[test]
fn nominal_unknown_types_preserve_order_and_failed_analysis_does_not_publish_bindings() {
    let mut session = Session::new().unwrap();
    session
        .eval("(def counter 0) (def next (fn [] (def counter (+ counter 1))))")
        .unwrap();
    let before = session.stats().binding_cells;
    for source in [
        "(deftype Leaked []) (defprotocol BadProtocol (bad []))",
        "(deftype Leaked [value value])",
        "(deftype Leaked [^:unsupported-field-attribute value])",
        "(defprotocol BadProtocol (bad [this] [other]))",
        "(defprotocol BadProtocol (bad [this])) (deftype Leaked [] BadProtocol (other [this] 7))",
        "(defprotocol BadProtocol (bad [this])) (deftype Leaked [] BadProtocol (bad [this x] x))",
        "(defprotocol BadProtocol (bad [this] [this x])) (deftype Leaked [] BadProtocol (bad ([this] 7) ([this x] x)))",
        "(new UnknownType 7)",
    ] {
        let error = session.eval(source).unwrap_err();
        let SessionError::Compile(diagnostic) = error else {
            panic!("expected located compile rejection for {source}")
        };
        assert!(
            diagnostic.span.start < diagnostic.span.end && diagnostic.span.end <= source.len(),
            "{source}: {diagnostic:?}"
        );
        assert_eq!(session.stats().binding_cells, before, "{source}");
    }
    assert!(matches!(
        session.eval("Leaked"),
        Err(SessionError::Compile(_))
    ));
    assert!(matches!(
        session.eval("->Leaked"),
        Err(SessionError::Compile(_))
    ));
    assert!(matches!(
        session.eval("BadProtocol"),
        Err(SessionError::Compile(_))
    ));
    assert!(matches!(
        session.eval("(new (do (next) 7) (next) (next))"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(eval_number(&mut session, "counter"), num(3.0));
    assert_eq!(eval_number(&mut session, "(+ 20 22)"), num(42.0));
}

#[test]
fn nominal_empty_extensions_return_the_shared_non_boolean_protocol_marker() {
    let mut session = Session::new().unwrap();
    session
        .eval("(defprotocol MarkerProtocol) (deftype MarkerA []) (deftype MarkerB [])")
        .unwrap();
    let a = session
        .eval("(extend-type MarkerA MarkerProtocol)")
        .unwrap();
    let b = session
        .eval("(extend-type MarkerB MarkerProtocol)")
        .unwrap();
    session.collect().unwrap();
    session
        .inspect(&a, |mut store, value| {
            assert!(sentinel_tag(&mut store, &value)?.is_none());
            let reference = value.unwrap_anyref().unwrap();
            let descriptor = reference.as_struct(&store)?.unwrap();
            assert_eq!(descriptor.field(&mut store, 0)?.unwrap_i64(), 0);
            Ok(())
        })
        .unwrap();
    let a_reference = session
        .inspect(&a, |store, value| {
            Ok(value.unwrap_anyref().unwrap().to_owned_rooted(store)?)
        })
        .unwrap();
    assert!(
        session
            .inspect(&b, |store, value| wasmtime::Rooted::ref_eq(
                &store,
                &a_reference,
                value.unwrap_anyref().unwrap()
            ))
            .unwrap()
    );
}

#[test]
fn nominal_undefined_constructor_results_preserve_truthiness_and_reject_arithmetic() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol UndefinedReader (undefined-field [this])) (deftype UndefinedType [value] UndefinedReader (undefined-field [this] value))").unwrap();
    for source in [
        "(+ (undefined-field (UndefinedType.)) 1)",
        "(+ (UndefinedType 7) 1)",
        r#"(+ (undefined-field (UndefinedType.)) "x")"#,
    ] {
        // Both values decode nil-like and, like nil, are not number operands.
        assert_eq!(thrown(&mut session, source), "+ requires number operands", "{source}");
    }
    assert_eq!(
        eval_number(&mut session, "(if (undefined-field (UndefinedType.)) 7 9)"),
        num(9.0)
    );
}

#[test]
fn nominal_review_grouped_extension_and_protocol_expression_operands() {
    let mut session = Session::new().unwrap();
    for source in [
        "(+ (defprotocol ReviewNumberProtocol) 1)",
        "(+ (defprotocol ReviewStringProtocol) \"x\")",
    ] {
        assert_eq!(thrown(&mut session, source), "+ requires number operands", "{source}");
    }
    session.eval("(defprotocol ReviewGroupedProtocol (review-grouped [this] [this x])) (deftype ReviewGrouped []) (def review-object (ReviewGrouped.)) (extend-type ReviewGrouped ReviewGroupedProtocol (review-grouped ([this] 7) ([this x] (+ x 7))))").unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(review-grouped review-object)"),
        num(7.0)
    );
    assert_eq!(
        eval_number(&mut session, "(review-grouped review-object 11)"),
        num(18.0)
    );
}
