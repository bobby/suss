//! Acceptance regressions for one cumulative Macro-phase fuel budget across a
//! complete source-fragment expansion. These use public Session APIs and small
//! test-only fuel limits; production defaults are not changed.
use std::{
    sync::{OnceLock, Mutex, mpsc},
    thread,
    time::Duration,
};

use suss_compile::{
    portable::{self, SourceOrigin, resolve::Phase},
    portable_macros::CompiledMacros,
    portable_session::{Session, SessionError},
};
use suss_reader::{Symbol, forms::{Kind, read_forms}};
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Linker},
};

const SMALL_OPERATION_FUEL: u64 = 100_000;

fn fuel_failure(error: SessionError) {
    let message = error.to_string().to_lowercase();
    assert!(
        message.contains("out of fuel") || message.contains("all fuel consumed by webassembly"),
        "expected a real fuel trap: {message}"
    );
    assert!(
        message.contains("compiled macro expansion failed during "),
        "failure must be attributed to a source macro expansion stage: {message}"
    );
}

fn number(session: &mut Session, value: &suss_compile::portable_session::SessionValue) -> i64 {
    session
        .inspect(value, |store, value| {
            let Some(suss_compile::portable_session::RuntimeNumber::Long(long)) =
                suss_compile::portable_session::runtime_number(store, &value)?
            else {
                panic!("expected a portable long")
            };
            Ok(long)
        })
        .unwrap()
}

fn boolean(session: &mut Session, value: &suss_compile::portable_session::SessionValue) -> bool {
    session
        .inspect(value, |mut store, value| {
            Ok(
                match suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
                {
                    2 => false,
                    4 => true,
                    other => panic!("unexpected Boolean representation {other}"),
                },
            )
        })
        .unwrap()
}

#[test]
fn macros_cannot_mutate_transported_metadata_storage() {
    // Built-in internals are private to suss.core (design decision 2026-10-25),
    // so transported compiler data is immutable: the write fails and later
    // invocations still observe the source metadata.
    const OBSERVE: &str = r#"(defmacro inspect-audit [replacement]
      (let [info (get (get (get &env :ns) :defs) 'review-metadata-target)
            audit (get (get info :meta) :audit)]
        (if replacement (aset (.-arr audit) 1 replacement) nil)
        (get audit :x)))"#;
    for mut caller in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        caller.eval("(def ^{:audit {:x 17}} review-metadata-target 0)").unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        macros.define(OBSERVE).unwrap();
        let first = caller.eval_with_macros("(inspect-audit nil)", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &first), 17);
        assert!(caller.eval_with_macros("(inspect-audit 99)", &mut macros).is_err(),
            "a macro must not reach the backing storage of transported metadata");
        caller.collect().unwrap();
        let target = caller.eval("review-metadata-target").unwrap();
        assert_eq!(number(&mut caller, &target), 0);
        let again = caller.eval_with_macros("(do (inspect-audit nil))", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &again), 17);
    }
}

#[test]
fn independent_macro_calls_in_one_fragment_share_fuel_and_next_repl_input_recovers() {
    let mut macros = CompiledMacros::new().unwrap();
    macros.define("(defmacro cheap [x] x)").unwrap();
    macros.set_operation_fuel(SMALL_OPERATION_FUEL);
    let mut repl = Session::new_repl().unwrap();

    // A single call establishes that each expansion is comfortably below the
    // configured budget. Keep that exact setting for the multi-call input.
    let one = repl.eval_with_macros("(cheap 7)", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &one), 7);

    // Every macro call is cheap on its own, while their aggregate work exceeds
    // one operation budget. Resetting fuel at each transformer root would let
    // this whole input through, which is the regression this test prevents.
    let calls = (0..512).map(|_| "(cheap 1)").collect::<Vec<_>>().join(" ");
    let source = format!("(do (def must-not-publish 99) {calls})");
    fuel_failure(repl.eval_with_macros(&source, &mut macros).unwrap_err());
    let missing = repl
        .eval_with_macros("must-not-publish", &mut macros)
        .unwrap_err();
    assert!(
        missing.to_string().contains("Unresolved"),
        "partial declaration was published: {missing}"
    );
    // A later REPL input receives the same configured budget and remains usable.
    let recovered = repl.eval_with_macros("(cheap 42)", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
}

#[test]
fn recursive_macro_reexpansion_does_not_reset_the_fragment_budget() {
    let mut macros = CompiledMacros::new().unwrap();
    macros
        .define("(defmacro descend [n] (if (= n 0) 42 (list 'descend (dec n))))")
        .unwrap();
    macros.set_operation_fuel(SMALL_OPERATION_FUEL);
    let mut repl = Session::new_repl().unwrap();

    // A shallow chain is below the limit; one deeper chain contains many
    // individually small re-expansions in the same source operation.
    let shallow = repl.eval_with_macros("(descend 1)", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &shallow), 42);
    fuel_failure(
        repl.eval_with_macros("(descend 512)", &mut macros)
            .unwrap_err(),
    );
    let recovered = repl.eval_with_macros("(descend 1)", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
}

#[test]
fn source_metadata_observer_and_nonobserver_survive_macro_input_and_result_transport() {
    for mut repl in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define("(defmacro observe-call [x] (list 'quote (= (:marker (meta &form)) 73)))")
            .unwrap();
        macros.define("(defmacro ignore-call [x] x)").unwrap();
        macros
            .define("(defmacro observe-argument [x] (list 'quote (:payload (meta x))))")
            .unwrap();
        macros.set_operation_fuel(2_000_000);

        // The first macro observes call-site metadata through &form and its
        // quoted result crosses the expanded-result transport. The second
        // deliberately ignores &form while returning an explicit child form.
        let observed = repl
            .eval_with_macros("^{:marker 73} (observe-call (+ 40 2))", &mut macros)
            .unwrap();
        assert!(boolean(&mut repl, &observed));

        let ignored = repl
            .eval_with_macros(
                "^{:marker 73} (ignore-call ^{:payload 19} (+ 40 2))",
                &mut macros,
            )
            .unwrap();
        assert_eq!(number(&mut repl, &ignored), 42);

        // Explicit nested argument metadata remains observable to a macro that
        // does not inspect the implicit caller form.
        let child_metadata = repl
            .eval_with_macros("(observe-argument ^{:payload 19} (+ 40 2))", &mut macros)
            .unwrap();
        assert_eq!(number(&mut repl, &child_metadata), 19);
    }
}

fn component_engine() -> Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .wasm_component_model(true)
                .wasm_component_model_implements(true)
                .consume_fuel(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&config).unwrap()
        })
        .clone()
}

#[test]
fn interrupted_macro_expansion_recovers_for_repl_and_aot_with_same_fuel_setting() {
    let mut macros = CompiledMacros::new().unwrap();
    let (entered, waiting) = mpsc::sync_channel(1);
    let (requested, resume) = mpsc::sync_channel(1);
    let resume = Mutex::new(resume);
    macros.install_observation_hook(move |_, _| {
        entered.send(()).map_err(|error| wasmtime::Error::msg(error.to_string()))?;
        // Hold the actual guest invocation until the controller has requested
        // cancellation. This removes the race with a fast two-million-fuel loop
        // without changing its allowance or accepting fuel exhaustion instead.
        resume.lock().unwrap().recv_timeout(Duration::from_secs(5))
            .map_err(|error| wasmtime::Error::msg(error.to_string()))?;
        Ok(0)
    }).unwrap();
    macros
        .define("(defmacro spin [] (suss.harness.observation/capture 1) (loop [] (recur)))")
        .unwrap();
    macros
        .define("(defmacro recover-value [x] (list '+ x 2))")
        .unwrap();
    let operation_fuel = 2_000_000;
    macros.set_operation_fuel(operation_fuel);
    let mut repl = Session::new_repl().unwrap();
    let warm = repl
        .eval_with_macros("(recover-value 0)", &mut macros)
        .unwrap();
    assert_eq!(number(&mut repl, &warm), 2);

    let interrupt = macros.interrupt_handle();
    let interrupt_thread = thread::spawn(move || {
        let observed = waiting.recv_timeout(Duration::from_secs(5)).is_ok();
        interrupt.interrupt();
        let _ = requested.send(());
        observed
    });
    let error = repl.eval_with_macros("(spin)", &mut macros).unwrap_err();
    assert!(interrupt_thread.join().unwrap(), "the actual Macro guest must reach the cancellation handshake");
    assert!(
        error.to_string().to_lowercase().contains("interrupted"),
        "expected explicit interruption, got {error}"
    );

    // Do not increase fuel after the interruption. The next public REPL
    // operation should succeed with the same test budget.
    let recovered = repl
        .eval_with_macros("(recover-value 40)", &mut macros)
        .unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
    // Exercise the recovered Macro session through the public fragment->AOT
    // path and execute the resulting component, again without changing fuel.
    let source = "(ns user) (def calculate (fn [] (recover-value 40)))";
    let core = portable::bootstrap::shipped(Phase::Runtime).unwrap();
    let fragment = portable::prepare_fragment_forms_with_origin(
        read_forms(source).unwrap(),
        0..source.len(),
        &core.environment,
        Phase::Runtime,
        &mut macros,
        Some(&SourceOrigin::new(source, Some("recovery.sus".into()))),
    )
    .unwrap();
    let mut resolve = portable::aot::Resolve::new();
    let package = resolve
        .push_str(
            "api.wit",
            "package test:macro-recovery; world api { export calculate: func() -> f64; }",
        )
        .unwrap();
    let world = *resolve.packages[package].worlds.values().next().unwrap();
    let bytes = portable::aot::component(
        &[core.clone(), fragment],
        &resolve,
        world,
        &[("calculate".into(), Symbol::parse("user/calculate"))],
    )
    .unwrap();
    let engine = component_engine();
    let component = Component::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    store.set_fuel(20_000_000).unwrap();
    let instance = Linker::<()>::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let calculate = instance
        .get_typed_func::<(), (f64,)>(&mut store, "calculate")
        .unwrap();
    assert_eq!(
        calculate.call(&mut store, ()).unwrap().0.to_bits(),
        42.0f64.to_bits()
    );
}

#[test]
fn exhausted_expansion_preserves_effects_already_executed_in_the_macro_store() {
    let mut macros = CompiledMacros::new().unwrap();
    macros.define("(defmacro record-effect [x] (do (defonce expansion-effects (atom 0)) (reset! expansion-effects x) (loop [n 20] (if (= n 0) x (recur (dec n))))))").unwrap();
    macros
        .define("(defmacro observed-expansion-effect [] @expansion-effects)")
        .unwrap();
    macros.set_operation_fuel(SMALL_OPERATION_FUEL);
    let mut repl = Session::new_repl().unwrap();
    let first = repl
        .eval_with_macros("(record-effect 7)", &mut macros)
        .unwrap();
    assert_eq!(number(&mut repl, &first), 7);
    // The old 32-call batch now fits this same budget in the current compiler.
    // Each call still fits independently; the larger batch must exhaust one
    // cumulative budget after executing effects, then recover with the same limit.
    let calls = (0..128)
        .map(|_| "(record-effect 1)")
        .collect::<Vec<_>>()
        .join(" ");
    let error = repl
        .eval_with_macros(&format!("(do {calls})"), &mut macros)
        .unwrap_err();
    fuel_failure(error);
    let observed = repl
        .eval_with_macros("(observed-expansion-effect)", &mut macros)
        .unwrap();
    assert_eq!(
        number(&mut repl, &observed),
        1,
        "the failed operation must actually execute an effect and retain it"
    );
    let recovered = repl
        .eval_with_macros("(record-effect 42)", &mut macros)
        .unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
}



#[test]
fn infinite_lazy_expanded_result_exhausts_without_publication_and_preserves_effects() {
    for mut caller in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        macros.define("(defmacro lazy-spin [] (do (defonce lazy-realization-effects (atom 0)) (reset! lazy-realization-effects 1) (new cljs.core/LazySeq nil (fn [] (do (reset! lazy-realization-effects (+ (* @lazy-realization-effects 10) 2)) (loop [] (recur)))) nil nil)))").unwrap();
        macros.define("(defmacro lazy-effects [] @lazy-realization-effects)").unwrap();
        macros.define("(defmacro lazy-recover [] 42)").unwrap();
        // Dedicated negative allowance, not the semantic-corpus calibration.
        // Recovery and effect inspection retain this exact configured budget.
        macros.set_operation_fuel(2_000_000);
        caller.eval("(def lazy-stable 7)").unwrap();
        let warm = caller.eval_with_macros("(lazy-recover)", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &warm), 42);
        let source = "(def lazy-unpublished 99) (lazy-spin)";
        let start = source.find("(lazy-spin)").unwrap();
        let before = caller.stats();
        let error = caller.eval_with_macros(source, &mut macros).unwrap_err();
        let SessionError::Compile(diagnostic) = &error else {
            panic!("expected source-located compilation failure: {error}");
        };
        assert_eq!(diagnostic.span, start..source.len());
        assert!(diagnostic.message.contains("during expanded result transport"),
                "transformer must return before realization fails: {diagnostic:?}");
        fuel_failure(error);
        assert_eq!(caller.stats(), before, "failed result must not publish code/bindings");
        let missing = caller.eval("lazy-unpublished").unwrap_err();
        assert!(missing.to_string().contains("Unresolved"), "{missing}");
        let stable = caller.eval("lazy-stable").unwrap();
        assert_eq!(number(&mut caller, &stable), 7);
        // 12 proves ordered transformer effect 1 then thunk effect (1*10)+2.
        // Prior Macro effects survive; Runtime compilation is not published.
        let effects = caller.eval_with_macros("(lazy-effects)", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &effects), 12);
        caller.collect().unwrap();
        let recovered = caller.eval_with_macros("(lazy-recover)", &mut macros).unwrap();
        assert_eq!(number(&mut caller, &recovered), 42);
    }
}


#[path = "support/completed_macro_work.rs"]
mod completed_macro_work;

#[test]
fn expansion_inspection_observes_lexical_calls_without_publishing_or_running_runtime_code() {
    use portable::expansion::Expansion;
    let mut macros = CompiledMacros::new().unwrap();
    let mut repl = Session::new_repl().unwrap();
    let source = r#"(defmacro inner [] (if (contains? (get &env :locals) 'x) 42 0))
(defmacro outer [] (list 'inner))
(def hidden (let [x 7] (outer)))
(throw 99)"#;
    let trace = Expansion::default()
        .inspect_input(&mut repl, source, &mut macros)
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("inspect.sus");
    std::fs::write(&path, source).unwrap();
    let file = Expansion::default().inspect_file(&path, &[]).unwrap();
    for calls in [&trace, &file] {
        let outer = calls.iter().position(|call| call.name == "outer").unwrap();
        assert_eq!(calls[outer].position.unwrap().line, 3);
        assert_eq!(calls[outer + 1].name, "inner");
        assert_eq!(
            calls[outer + 1].result.kind,
            read_forms("42").unwrap()[0].kind
        );
    }
    assert!(
        file.iter()
            .any(|call| call.name == "outer" && call.path.as_ref() == Some(&path))
    );
    for input in ["hidden", "(outer)"] {
        assert!(
            repl.eval_with_macros(input, &mut macros).is_err(),
            "{input} published"
        );
    }
    let value = repl.eval_with_macros("42", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &value), 42);
}

#[test]
fn expansion_policy_bounds_invocation_without_replenishing_at_nested_boundaries() {
    use portable::expansion::Expansion;
    let mut macros = CompiledMacros::new().unwrap();
    macros.define("(defmacro cheap [x] x)").unwrap();
    let mut repl = Session::new_repl().unwrap();
    let literal = Expansion::limited(0)
        .run(|| repl.eval_with_macros("73", &mut macros))
        .unwrap();
    assert_eq!(number(&mut repl, &literal), 73);
    let error = Expansion::limited(0)
        .run(|| {
            Expansion::default().run(|| repl.eval_with_macros("(def never (cheap 1))", &mut macros))
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("Expansion fuel exhausted"),
        "{error}"
    );
    assert!(repl.eval_with_macros("never", &mut macros).is_err());
    let recovered = repl.eval_with_macros("(cheap 42)", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
}

#[test]
fn expansion_cancellation_targets_the_running_transformer_and_retires_on_failure() {
    use portable::expansion::Expansion;
    let expansion = Expansion::default();
    let controller = expansion.cancellation();
    let inside = controller.clone();
    let mut macros = CompiledMacros::new().unwrap();
    macros
        .install_observation_hook(move |_, _| {
            inside.cancel();
            Ok(0)
        })
        .unwrap();
    macros
        .define("(defmacro stop [] (suss.harness.observation/capture 1) (loop [] (recur)))")
        .unwrap();
    macros.define("(defmacro recover [] 42)").unwrap();
    let mut repl = Session::new_repl().unwrap();
    let policy = portable::memory::Policy { work_bytes: 1 << 20, ..Default::default() };
    let (cancelled, used) = policy.measure(|| {
        expansion.run(|| repl.eval_with_macros("(stop)", &mut macros))
    });
    assert!(used.total > 0 && used.total < policy.work_bytes);
    let failure = cancelled.unwrap_err();
    assert!(
        failure.to_string().to_lowercase().contains("interrupt"),
        "{failure}"
    );
    controller.cancel();
    let (next, _) = policy.measure(|| repl.eval_with_macros("(recover)", &mut macros));
    let recovered = next.unwrap();
    assert_eq!(number(&mut repl, &recovered), 42);
}

#[test]
fn expansion_limit_is_cumulative_across_calls_but_new_inputs_get_fresh_limits() {
    use portable::expansion::Expansion;
    let mut macros = CompiledMacros::new().unwrap();
    macros.define("(defmacro cheap [x] x)").unwrap();
    let mut repl = Session::new_repl().unwrap();
    let one = |repl: &mut Session, macros: &mut CompiledMacros| {
        Expansion::limited(SMALL_OPERATION_FUEL)
            .run(|| repl.eval_with_macros("(cheap 42)", macros))
            .unwrap()
    };
    let warm = one(&mut repl, &mut macros);
    assert_eq!(number(&mut repl, &warm), 42);
    let calls = "(cheap 1) ".repeat(512);
    let err = Expansion::limited(SMALL_OPERATION_FUEL)
        .run(|| repl.eval_with_macros(&format!("(do {calls})"), &mut macros))
        .unwrap_err();
    assert!(
        err.to_string().contains("Expansion fuel exhausted"),
        "{err}"
    );
    let recovered = one(&mut repl, &mut macros);
    assert_eq!(number(&mut repl, &recovered), 42);
}

#[test]
fn memory_admission_measures_work_and_preserves_live_values_across_rejection_and_gc() {
    use portable::memory::Policy;
    let mut macros = CompiledMacros::new().unwrap();
    macros
        .define("(defmacro lexical [] (if (get (get &env :locals) 'x) 42 0))")
        .unwrap();
    let mut repl = Session::new_repl().unwrap();
    let retained = repl
        .eval_with_macros(
            "(def counter 0) (set! counter (+ 1 counter)) 42",
            &mut macros,
        )
        .unwrap();
    let input = "(let [^:tagged x 7] (lexical))";
    let (value, measured) = Policy::default().measure(|| repl.eval_with_macros(input, &mut macros));
    eprintln!("measured {measured:?}, session {:?}", repl.stats());
    assert_eq!(number(&mut repl, &value.unwrap()), 42);
    assert!(
        measured.source > 0 && measured.forms > 0 && measured.graph > 0 && measured.artifacts > 0
    );
    let small = Policy {
        work_bytes: measured.source + measured.forms,
        ..Policy::default()
    };
    for _ in 0..2 {
        let (result, _) = small.measure(|| repl.eval_with_macros(input, &mut macros));
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("memory admission") && error.contains("graph"),
            "{error}"
        );
        repl.collect().unwrap();
        assert_eq!(number(&mut repl, &retained), 42);
    }
    let never = format!("(def never [{}])", "1 ".repeat(40_000));
    let (error, _) = Policy {
        work_bytes: 1 << 20,
        ..Policy::default()
    }
    .measure(|| repl.eval_with_macros(&never, &mut macros));
    assert!(error.unwrap_err().to_string().contains("reader forms"));
    assert!(repl.eval_with_macros("never", &mut macros).is_err());
    let before = repl.stats();
    let (error, _) = Policy {
        resident_bytes: before.resident_artifact_bytes,
        ..Policy::default()
    }
    .measure(|| repl.eval_with_macros("(def no-room 23)", &mut macros));
    assert!(error.unwrap_err().to_string().contains("resident"));
    assert_eq!(
        repl.stats().resident_artifact_bytes,
        before.resident_artifact_bytes
    );
    let counter = repl.eval_with_macros("counter", &mut macros).unwrap();
    assert_eq!(number(&mut repl, &counter), 1);
    let again = repl.eval_with_macros(input, &mut macros).unwrap();
    assert_eq!(number(&mut repl, &again), 42);
}
