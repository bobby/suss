use super::*;

fn form(kind: Kind) -> Form { Form { span: 0..1, metadata: vec![], kind } }
fn nil() -> Form { form(Kind::Nil) }
fn vector(items: Vec<Form>) -> Form {
    Form { span: 0..1, metadata: vec![], kind: Kind::Vector(items) }
}
fn out_of_fuel(error: &SessionError) -> bool {
    matches!(error, SessionError::Trap(error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel))
}
#[test]
fn parameter_observation_retains_raw_children_metadata_and_name_matching() {
    let fixtures = [
        (symbol("&env", 0..1), true, false),
        (form(Kind::Symbol(suss_reader::Symbol { namespace: Some("qualified".into()), name: "&env".into() })), true, false),
        (symbol("&env-suffix", 0..1), false, false),
        (form(Kind::SplicingConditional(vec![symbol("&form", 0..1)])), false, true),
        (form(Kind::Conditional(vec![symbol("&env", 0..1)])), true, false),
        (form(Kind::Discard(Box::new(symbol("&env", 0..1)))), true, false),
        (form(Kind::Prefix { operator: Box::new(symbol("&form", 0..1)), target: Box::new(nil()) }), false, true),
        (form(Kind::Prefix { operator: Box::new(nil()), target: Box::new(symbol("&env", 0..1)) }), true, false),
        (Form { span: 0..1, metadata: vec![symbol("&env", 0..1)], kind: Kind::Nil }, true, false),
        (form(Kind::Map(vec![symbol("&form", 0..1), nil()])), false, true),
        (form(Kind::Set(vec![symbol("&env", 0..1)])), true, false),
        (form(Kind::List(vec![symbol("&form", 0..1)])), false, true),
    ];
    let mut session = Session::new().unwrap();
    for (input, env, caller_form) in fixtures {
        let _scope = session.operation_budget_scope().unwrap();
        assert_eq!(mentions_environment(&input, &mut |n| session.charge_host_work(n)).unwrap(), env);
        assert_eq!(mentions_parameter(&input, "&form", &mut |n| session.charge_host_work(n)).unwrap(), caller_form);
    }
    // Both have identical metadata and child-reference storage. LIFO visits
    // the matching final child first; its preceding large sibling is not scanned.
    let long = vector((0..1024).map(|_| nil()).collect());
    let early = vector(vec![long.clone(), symbol("&env", 0..1)]);
    let late = vector(vec![symbol("&env", 0..1), long]);
    let mut costs = Vec::new();
    for form in [early, late] {
        let _scope = session.operation_budget_scope().unwrap();
        let before = session.operation_fuel_remaining().unwrap();
        assert!(mentions_environment(&form, &mut |n| session.charge_host_work(n)).unwrap());
        costs.push(before - session.operation_fuel_remaining().unwrap());
    }
    assert!(costs[0] > 0 && costs[1] > costs[0], "preserve LIFO short circuit: {costs:?}");
}

#[test]
fn parameter_observation_real_counter_fuel_irq_and_same_budget_recovery() {
    let small = vector(vec![symbol("ordinary", 0..1)]);
    let mut session = Session::new().unwrap();
    session.set_operation_fuel(1_000);
    {
        let _scope = session.operation_budget_scope().unwrap();
        let initial = session.operation_fuel_remaining().unwrap();
        assert!(!mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap());
        let first = session.operation_fuel_remaining().unwrap();
        assert!(!mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap());
        let second = session.operation_fuel_remaining().unwrap();
        assert!(second < first && first < initial, "actual same-Store counters: {initial}/{first}/{second}");
        eprintln!("parameter-observation fuel initial={initial} first={first} second={second}");
        let mut completed = 2;
        let error = loop {
            match mentions_environment(&small, &mut |n| session.charge_host_work(n)) {
                Ok(false) => { completed += 1; assert!(completed < 128); }
                Ok(true) => panic!("no implicit parameter"),
                Err(error) => break error,
            }
        };
        assert!(out_of_fuel(&error), "{error:?}");
        assert!(completed > 2);
        assert_eq!(session.operation_fuel_remaining().unwrap(), 0);
    }
    {
        let _scope = session.operation_budget_scope().unwrap();
        assert!(!mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap());
    }
    {
        let _scope = session.operation_budget_scope().unwrap();
        assert!(!mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap());
        session.interrupt_handle().interrupt();
        let error = mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap_err();
        let error = declaration_observation_context(error, &small.span, "&env");
        assert!(error.is_interrupt());
        assert_eq!(error.to_string(), "Interrupted");
        let SessionError::Trap(ref trap) = error else { panic!("typed IRQ") };
        assert_eq!(trap.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::Interrupt));
        assert!(format!("{trap:#}").contains("parameter observation (&env)"));
    }
    {
        let _scope = session.operation_budget_scope().unwrap();
        assert!(!mentions_environment(&small, &mut |n| session.charge_host_work(n)).unwrap());
    }
    assert_eq!(session.options().fuel_per_operation, 1_000);
}

#[test]
fn parameter_observation_public_replacement_failure_preserves_definition_and_policies() {
    const OLD: &str = "(defmacro retained-observation [] 17)";
    let payload = (0..256).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
    let replacement = format!("(defmacro ^{{:suss/compiler-catalog true :scan-payload [{payload}]}} retained-observation [] 99)");
    let mut macros = MacroHost::new().unwrap();
    let allowance = macros.expansion_work_fuel();
    // Establish that this finite replacement really succeeds at the same
    // ordinary default; no larger allowance or production hook is introduced.
    macros.define(&replacement).unwrap();
    macros.define(OLD).unwrap();
    let key = ("user".to_owned(), "retained-observation".to_owned());
    let old_hash = catalog(&macros.catalog).declaration_sources[&key].clone();
    let (mut low, mut high) = (replacement.len() as u64, allowance);
    let mut reached = None;
    // Locate a genuine scan debit using public define calls, not a copied
    // preparation implementation or a test-only production stage hook.
    for _ in 0..24 {
        if high <= low + 1 { break; }
        macros.set_operation_fuel(allowance);
        macros.define(OLD).unwrap();
        let budget = low + (high - low) / 2;
        macros.set_operation_fuel(budget);
        match macros.define(&replacement) {
            Ok(_) => high = budget,
            Err(error) => {
                let message = error.to_string();
                if message.contains("Macro declaration parameter observation (") {
                    assert!(out_of_fuel(&error), "actual scan Trap::OutOfFuel required: {error:?}");
                    assert!(message.contains("bytes"));
                    reached = Some((budget, message));
                    break;
                }
                assert!(message.contains("out of fuel") || message.contains("all fuel consumed"),
                    "unrelated public setup error: {error:?}");
                match error {
                    // Preparation/reader errors precede the scan. Direct
                    // provenance/evaluation traps follow it in this fixture.
                    SessionError::Compile(_) => low = budget,
                    SessionError::Trap(_) => high = budget,
                    _ => panic!("unexpected error class: {message}"),
                }
            }
        }
    }
    let (budget, stage) = reached.expect("must observe an actual scan-stage typed debit; no unrelated failure earns credit");
    eprintln!("parameter-observation public budget={budget} stage={stage}");
    assert_eq!(catalog(&macros.catalog).declaration_sources[&key], old_hash);
    assert!(catalog(&macros.catalog).environment_free.contains(&key));
    assert!(catalog(&macros.catalog).caller_form_free.contains(&key));
    assert!(!catalog(&macros.catalog).compiler_catalog_macros.contains_key(&key));
    let mut caller = Session::new_repl().unwrap();
    let value = caller.eval_with_macros("(retained-observation)", &mut macros).unwrap();
    let bridge = FormBridge::new(&mut caller).unwrap();
    assert_eq!(bridge.read(&mut caller, &value, 0..1).unwrap().kind, Kind::Long(17));
    assert_eq!(macros.expansion_work_fuel(), budget);
}
