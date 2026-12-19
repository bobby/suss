//! Dynamic scope executes in the persistent ABI runtime; no source replay.
use suss_cli::portable_session::{Session, SessionError, SessionValue};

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
fn eval(session: &mut Session, source: &str) -> Number {
    let value = session.eval(source).unwrap();
    number(session, &value)
}

#[test]
fn binding_initializers_are_parallel_and_nested_scopes_restore_current_values() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *x* 1) (def ^{:dynamic true} *y* 2)")
        .unwrap();
    assert_eq!(
        eval(&mut s, "(binding [*x* 7 *y* *x*] (+ (* *x* 10) *y*))"),
        num(71.0)
    );
    assert_eq!(eval(&mut s, "*x*"), num(1.0));
    assert_eq!(eval(&mut s, "*y*"), num(2.0));
    assert_eq!(
        eval(
            &mut s,
            "(binding [*x* 2] (+ (* (binding [*x* 7] *x*) 10) *x*))"
        ),
        num(72.0)
    );
    assert_eq!(
        eval(&mut s, "(binding [*x* 7 *x* 9] *x*)"),
        num(9.0)
    );
    assert_eq!(eval(&mut s, "*x*"), num(1.0));
    assert_eq!(
        eval(
            &mut s,
            "(binding [*x* nil *y* false] (+ (if *x* 1 10) (if *y* 2 20)))"
        ),
        num(30.0)
    );
}

#[test]
fn binding_is_visible_to_old_functions_but_escaped_readers_do_not_capture_scope() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1) (def read-value (fn [] *value*))")
        .unwrap();
    assert_eq!(
        eval(&mut s, "(binding [*value* 7] (read-value))"),
        num(7.0)
    );
    let escaped = s.eval("(binding [*value* 7] (fn [] *value*))").unwrap();
    let captured = s
        .eval("(binding [*value* 7] (let [saved *value*] (fn [] saved)))")
        .unwrap();
    s.collect().unwrap();
    let result = s.invoke(&escaped, &[]).unwrap();
    assert_eq!(number(&mut s, &result), num(1.0));
    let result = s.invoke(&captured, &[]).unwrap();
    assert_eq!(number(&mut s, &result), num(7.0));
    s.eval("(def ^:dynamic *value* 42)").unwrap();
    s.collect().unwrap();
    let result = s.invoke(&escaped, &[]).unwrap();
    assert_eq!(number(&mut s, &result), num(42.0));
}

#[test]
fn initializer_and_body_definitions_survive_cleanup_and_failed_initializers_keep_effects() {
    // Pinned Clojure controls in binding-initializer-effects-primary and
    // binding-root-effects-primary retain root definitions across frame exit.
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1)").unwrap();
    assert_eq!(
        eval(
            &mut s,
            "(binding [*value* (do (def ^:dynamic *value* 2) 7)] *value*)"
        ),
        num(7.0)
    );
    assert_eq!(eval(&mut s, "*value*"), num(2.0));
    assert_eq!(
        eval(
            &mut s,
            "(try (binding [*value* (do (def ^:dynamic *value* 2) (throw 7))] 42) (catch :default error *value*))"
        ),
        num(2.0)
    );
    assert!(matches!(s.eval("(set! *value* 1)"), Err(SessionError::Language(_))));
    assert_eq!(eval(&mut s, "*value*"), num(2.0));
    s.eval("(def ^:dynamic *value* 1)").unwrap();
    assert_eq!(
        eval(
            &mut s,
            "(binding [*value* 7] (try (binding [*value* (do (set! *value* 8) (throw 9))] 42) (catch :default error *value*)))"
        ),
        num(8.0)
    );
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
    s.eval("(binding [*value* 7] (set! *value* 9))").unwrap();
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
    s.eval("(binding [*value* 7] (def ^:dynamic *value* 9))").unwrap();
    assert_eq!(eval(&mut s, "*value*"), num(9.0));
}

#[test]
fn binding_cleanup_restores_after_throw_and_runs_inside_finally_before_outer_handlers() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1) (def seen 0)").unwrap();
    assert_eq!(
        eval(
            &mut s,
            "(try (binding [*value* 7] (throw *value*)) (catch :default error (+ (* error 10) *value*)))"
        ),
        num(71.0)
    );
    assert_eq!(
        eval(
            &mut s,
            "(try (binding [*value* 7] (try (throw 42) (finally (def seen *value*)))) (catch :default error (+ seen *value*)))"
        ),
        num(8.0)
    );
    assert_eq!(
        eval(
            &mut s,
            "(try (binding [*value* 7] (try (throw 9) (finally (throw *value*)))) (catch :default error (+ (* error 10) *value*)))"
        ),
        num(71.0)
    );
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
}

#[test]
fn with_redefs_keeps_macro_calls_and_rebinds_actual_function_values() {
    let mut s = Session::new().unwrap();
    s.eval("(def ordinary (fn [] 1)) (def plain 1)").unwrap();
    assert_eq!(
        eval(&mut s, "(with-redefs [ordinary (fn [] 42)] (ordinary))"),
        num(42.0)
    );
    assert_eq!(eval(&mut s, "(ordinary)"), num(1.0));
    assert!(matches!(s.eval("(binding [plain 7] plain)"), Err(SessionError::Language(_))));
    assert_eq!(eval(&mut s, "plain"), num(1.0));
    assert_eq!(
        eval(&mut s, "(with-redefs [+ (fn [x y] 42)] (+ 1 2))"),
        num(3.0)
    );
    assert_eq!(
        eval(&mut s, "((with-redefs [+ (fn [x y] 42)] +) 1 2)"),
        num(42.0)
    );
    assert_eq!(eval(&mut s, "(+ 1 2)"), num(3.0));
}

#[test]
fn malformed_binding_and_assignment_fail_locally_without_publishing_declarations() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1)").unwrap();
    let before = s.stats().binding_cells;
    for source in [
        "(def leaked 7) (binding)",
        "(def leaked 7) (binding [*value*])",
        "(def leaked 7) (binding [missing 7] 42)",
        "(def leaked 7) (let [*value* 2] (binding [*value* 7] *value*))",
        "(def leaked 7) (let [local 2] (set! local 7))",
        "(def leaked 7) (set! missing 7)",
        "(def leaked 7) (set! *value*)",
        "(def leaked 7) (loop [x 0] (binding [*value* 7] (recur 1)))",
    ] {
        let SessionError::Compile(d) = s.eval(source).unwrap_err() else {
            panic!("located compile rejection: {source}")
        };
        assert!(d.span.start < d.span.end && d.span.end <= source.len());
        assert_eq!(s.stats().binding_cells, before, "{source}");
    }
    assert!(matches!(s.eval("leaked"), Err(SessionError::Compile(_))));
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
}

#[test]
fn fuel_traps_do_not_leak_dynamic_values_into_the_next_prompt_or_saved_function() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1)").unwrap();
    let saved = s
        .eval("(fn [] (binding [*value* 9] (loop [] (recur))))")
        .unwrap();
    s.set_operation_fuel(5_000);
    assert!(matches!(
        s.eval("(binding [*value* 7] (try (loop [] (recur)) (catch :default error 42)))"),
        Err(SessionError::Trap(_))
    ));
    s.set_operation_fuel(50_000);
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
    s.set_operation_fuel(5_000);
    assert!(matches!(s.invoke(&saved, &[]), Err(SessionError::Trap(_))));
    s.set_operation_fuel(50_000);
    assert_eq!(eval(&mut s, "*value*"), num(1.0));
}

#[test]
fn fuel_interruption_during_frame_pop_preserves_initializer_root_effect() {
    // binding-root-effects-primary/fuel-root-initializer-final-state observes
    // root2 after normal exit. Fuel interruption must preserve that prior effect.
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *value* 1) (def entered false)")
        .unwrap();
    let mut interrupted = 0;
    for fuel in (1..=1200).step_by(1) {
        s.set_operation_fuel(50_000);
        s.eval("(def ^:dynamic *value* 1) (def entered false)").unwrap();
        s.set_operation_fuel(fuel);
        let result = s.eval("(binding [*value* (do (def ^:dynamic *value* 2) 7)] (def entered true) 42)");
        s.set_operation_fuel(50_000);
        let entered = eval(&mut s, "(if entered 1 0)") == num(1.0);
        if entered {
            if matches!(result, Err(SessionError::Trap(_))) {
                interrupted += 1;
            }
            assert_eq!(eval(&mut s, "*value*"), num(2.0), "fuel {fuel}");
        }
    }
    assert!(interrupted > 0, "actually interrupt after body entry");
}

#[test]
fn nested_multi_target_pop_is_restartable_at_every_fuel_boundary() {
    // The actual primary fuel-nested-multiple-final-roots control observes3/4.
    // Sweep every existing fuel boundary without rolling back those root effects.
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *x* 1) (def ^:dynamic *y* 2) (def entered false)")
        .unwrap();
    let mut interrupted = 0;
    for fuel in 1..=4000 {
        // Each eval instantiates a module. Stay within Wasmtime's per-store
        // instance limit while still sweeping every fuel boundary.
        if fuel % 1000 == 0 {
            s = Session::new().unwrap();
        }
        s.set_operation_fuel(50_000);
        s.eval("(def ^:dynamic *x* 1) (def ^:dynamic *y* 2) (def entered false)")
            .unwrap();
        s.set_operation_fuel(fuel);
        let result = s.eval("(binding [*x* (do (def ^:dynamic *x* 3) 7) *y* (do (def ^:dynamic *y* 4) 8)] (binding [*x* (do (set! *x* 9) 11) *y* (do (set! *y* 10) 12) *x* 13] (def entered true) 42))");
        s.set_operation_fuel(50_000);
        if eval(&mut s, "(if entered 1 0)") == num(1.0) {
            if matches!(result, Err(SessionError::Trap(_))) {
                interrupted += 1;
            }
            assert_eq!(eval(&mut s, "*x*"), num(3.0), "x at fuel {fuel}");
            assert_eq!(eval(&mut s, "*y*"), num(4.0), "y at fuel {fuel}");
        }
    }
    assert!(interrupted > 0);
}

#[test]
fn closure_values_and_thrown_closures_survive_frame_restoration_and_gc() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *f* (fn [] 1))").unwrap();
    let replacement = s.eval("(binding [*f* (fn [] 42)] *f*)").unwrap();
    let thrown = match s.eval("(binding [*f* (fn [] 7)] (throw *f*))").unwrap_err() {
        SessionError::Language(value) => value,
        error => panic!("language closure payload: {error:?}"),
    };
    s.collect().unwrap();
    let value = s.invoke(&replacement, &[]).unwrap();
    assert_eq!(number(&mut s, &value), num(42.0));
    let value = s.invoke(&thrown, &[]).unwrap();
    assert_eq!(number(&mut s, &value), num(7.0));
    assert_eq!(eval(&mut s, "(*f*)"), num(1.0));
}

#[test]
fn root_redefinition_install_and_pop_are_recoverable_at_every_fuel_boundary() {
    let mut s = Session::new().unwrap();
    s.eval("(def ^:dynamic *root* 1) (def entered false) (def prefix 0)").unwrap();
    let mut interrupted = 0;
    let mut completed = 0;
    for fuel in 1..=4000 {
        // Each eval instantiates a module. Stay within Wasmtime's per-store
        // instance limit while still sweeping every fuel boundary.
        if fuel % 1000 == 0 {
            s = Session::new().unwrap();
        }
        s.set_operation_fuel(50_000);
        s.eval("(def ^:dynamic *root* 1) (def entered false) (def prefix 0)").unwrap();
        s.set_operation_fuel(fuel);
        let result = s.eval("(with-redefs [*root* 3] (def ^:dynamic *root* 2) (def prefix 8) (def entered true) 42)");
        s.set_operation_fuel(50_000);
        assert_eq!(eval(&mut s, "*root*"), num(1.0), "root must be restored at fuel {fuel}");
        if eval(&mut s, "(if entered 1 0)") == num(1.0) {
            assert_eq!(eval(&mut s, "prefix"), num(8.0), "unrelated prior effect survives fuel {fuel}");
            if matches!(result, Err(SessionError::Trap(_))) { interrupted += 1; }
            if result.is_ok() { completed += 1; }
        }
    }
    assert!(interrupted > 0 && completed > 0, "exercise both interrupted pop and complete scope exit");
}
