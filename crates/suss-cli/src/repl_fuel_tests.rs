use super::apply_repl_fuel_limits;
use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};
use suss_compile::portable::{ExpansionHost, DEFAULT_OPERATION_FUEL};

#[test]
fn repl_limits_default_to_unbounded_with_legacy_and_independent_compile_options() {
    let mut runtime = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    // Embedded sessions keep the finite default; only the REPL lifts it (#289).
    assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
    assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 10_000_000);
    for (eval, compile, expected_eval, expected_compile) in [
        (None, None, u64::MAX, u64::MAX),
        (Some(37), None, 37, 37),
        (None, Some(59), u64::MAX, 59),
        (Some(37), Some(59), 37, 59),
        (Some(0), None, 0, 0),
        (Some(37), Some(0), 37, 0),
        (Some(0), Some(59), 0, 59),
    ] {
        // Pure configuration cases; no guest operation at tiny/zero fuel.
        runtime.set_operation_fuel(DEFAULT_OPERATION_FUEL);
        macros.set_operation_fuel(DEFAULT_OPERATION_FUEL);
        apply_repl_fuel_limits(&mut runtime, &mut macros, eval, compile);
        assert_eq!(runtime.options().fuel_per_operation, expected_eval);
        assert_eq!(ExpansionHost::expansion_work_fuel(&macros), expected_compile);
    }
}

#[test]
fn repl_reset_preserves_distinct_finite_operation_budgets() {
    let mut runtime = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    apply_repl_fuel_limits(&mut runtime, &mut macros, Some(10_000_000), Some(20_000_000));
    assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
    assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 20_000_000);
    portable_repl::reset_compiled(&mut runtime, &mut macros).unwrap();
    assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
    assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 20_000_000);
    assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(+ 40 3)").unwrap(), "43");
}
