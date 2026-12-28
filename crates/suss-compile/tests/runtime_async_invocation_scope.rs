//! Invocation-scoped scheduler isolation using real portable source fragments.
//! Raw runtime/core bindings only: no bootstrap or Session private handles.
use suss_compile::portable_session::gc::*;
include!("support/async_harness.rs");

#[test]
fn invocation_scope_zero_initializer_is_untouched_by_pump_and_cancel_of_one_and_two() {
    let mut h = Harness::new();
    h.source("(def zero 0) (def one 0) (def two 0) (def clean-one 0) (def clean-two 0) (def initializer (suss.async/future* (def zero (+ zero 1))))");
    let zero = h.counts(0);
    assert_eq!(zero, (1, 1, 0));
    assert_eq!(h.enter(1), 0);
    h.source("(def dep-one (suss.internal.async/pending)) (def task-one (suss.async/future* (try (def one (+ one 1)) (suss.async/await* dep-one) (finally (def clean-one (+ clean-one 1))))))");
    assert_eq!(h.enter(2), 1);
    h.source("(def dep-two (suss.internal.async/pending)) (def task-two (suss.async/future* (try (def two (+ two 1)) (suss.async/await* dep-two) (finally (def clean-two (+ clean-two 1))))))");
    assert_eq!(h.enter(0), 2);
    assert!(h.run(1));
    assert!(h.run(2));
    assert_eq!(h.counts(0), zero);
    assert_eq!(h.number("zero"), 0);
    assert_eq!(h.number("one"), 1);
    assert_eq!(h.number("two"), 1);
    assert_eq!(h.counts(1), (1, 0, 0));
    assert_eq!(h.counts(2), (1, 0, 0));
    assert_eq!(h.cancel(1), 1);
    assert_eq!(h.cancel(1), 0);
    assert!(h.run(1));
    assert!(!h.run(1));
    assert_eq!(h.status("task-one"), 3);
    assert_eq!(
        h.status("dep-one"),
        0,
        "cancellation must not globally settle a shared dependency"
    );
    assert_eq!(h.number("clean-one"), 1);
    assert_eq!(h.number("clean-two"), 0);
    assert_eq!(h.counts(1), (0, 0, 0));
    assert_eq!(h.counts(2), (1, 0, 0));
    assert_eq!(h.counts(0), zero);
    let dependency = h.source("dep-two");
    let payload = h.source("42");
    assert_eq!(h.integer("future-resolve", &[dependency, payload]), 1);
    h.store.gc(None).unwrap();
    assert!(!h.run(1));
    assert!(h.run(2));
    assert!(!h.run(2));
    assert_eq!(h.status("task-two"), 1);
    assert_eq!(h.number("clean-two"), 1);
    assert_eq!(h.counts(2), (0, 0, 0));
    assert_eq!(h.counts(0), zero);
    assert_eq!(h.number("zero"), 0);
    assert!(h.run(0));
    assert!(!h.run(0));
    assert_eq!(h.number("zero"), 1);
    assert_eq!(h.number("one"), 1, "consumed source body is not replayed");
    assert_eq!(h.number("two"), 1);
    assert_eq!(h.counts(0), (0, 0, 0));
}

#[test]
fn invocation_scope_keys_preserve_all_i32_bits_without_aliasing_scope_zero_or_one() {
    let mut h = Harness::new();
    h.source("(def trace 0) (def initializer (suss.async/future* (def trace (+ trace 1000))))");
    let keys = [1, i32::MIN, i32::MIN + 1, -1];
    for (index, key) in keys.iter().copied().enumerate() {
        assert_eq!(h.enter(key), 0, "enter returns the exact previous key");
        h.source(&format!(
            "(def task-{index} (suss.async/future* (def trace (+ trace {}))))",
            1 << index
        ));
        assert_eq!(h.enter(0), key, "previous key must retain its high bits");
        assert_eq!(h.counts(key), (1, 1, 0));
    }
    assert_eq!(h.number("trace"), 0);
    for (index, key) in keys.iter().copied().enumerate() {
        assert_eq!(
            h.cancel(key ^ 0x4000_0000),
            0,
            "an unrelated bit pattern cannot cancel this owner"
        );
        assert!(h.run(key));
        assert!(!h.run(key));
        assert_eq!(h.counts(key), (0, 0, 0));
        assert_eq!(h.status(&format!("task-{index}")), 1);
        assert_eq!(h.number("trace"), ((1 << (index + 1)) - 1) as i64);
        assert_eq!(h.counts(0), (1, 1, 0));
        for other in keys.iter().copied().skip(index + 1) {
            assert_eq!(
                h.counts(other),
                (1, 1, 0),
                "pumping one key cannot consume another key"
            );
        }
        assert_eq!(h.enter(key), 0, "run restores the caller's selection");
        assert_eq!(h.enter(0), key);
    }
    assert!(h.run(0));
    assert!(!h.run(0));
    assert_eq!(h.number("trace"), 1015);
}

#[test]
fn invocation_scope_descendants_cleanup_and_trap_recovery_restore_caller_without_replay() {
    let mut h = Harness::new();
    h.source("(def trace 0) (def child nil) (def cleanup-child nil)");
    assert_eq!(h.enter(1), 0);
    h.source("(def dependency (suss.internal.async/pending)) (def parent (suss.async/future* (try (def trace (+ trace 1)) (def child (suss.async/future* (def trace (+ trace 10)))) (suss.async/await* dependency) (finally (def cleanup-child (suss.async/future* (def trace (+ trace 100))))))))");
    assert_eq!(h.enter(2), 1);
    assert!(h.run(1));
    assert_eq!(h.number("trace"), 1);
    assert_eq!(
        h.counts(1),
        (2, 1, 0),
        "descendant inherits executing owner, not caller scope2"
    );
    assert_eq!(h.counts(2), (0, 0, 0));
    assert_eq!(h.enter(3), 2);
    assert_eq!(h.enter(2), 3);
    assert!(h.run(1));
    assert_eq!(h.number("trace"), 11);
    assert_eq!(h.status("child"), 1);
    assert_eq!(h.counts(1), (1, 0, 0));
    assert_eq!(h.cancel(1), 1);
    assert!(h.run(1));
    assert_eq!(h.status("parent"), 3);
    assert_eq!(
        h.counts(1),
        (1, 1, 0),
        "cleanup-created child remains in the cancelled invocation"
    );
    assert_eq!(h.counts(2), (0, 0, 0));
    assert_eq!(h.enter(3), 2, "cleanup must restore caller selection");
    assert_eq!(h.enter(2), 3);
    h.store.gc(None).unwrap();
    assert!(h.run(1));
    assert!(!h.run(1));
    assert_eq!(h.status("cleanup-child"), 1);
    assert_eq!(h.number("trace"), 111);
    assert_eq!(h.counts(1), (0, 0, 0));

    assert_eq!(h.enter(i32::MIN), 2);
    h.source(
        "(def trapped (suss.async/future* (def trace (+ trace 1)) ((fn [] (loop [] (recur))))))",
    );
    assert_eq!(h.enter(2), i32::MIN);
    h.store.set_fuel(50_000).unwrap();
    let error = h
        .core
        .get_func(&mut h.store, "async-run-invocation")
        .unwrap()
        .call_rooted(&mut h.store, &[Val::I32(i32::MIN)], &mut [Val::I32(-1)])
        .expect_err("ordinary synchronous loop must actually exhaust fuel");
    assert_eq!(
        error.downcast_ref::<wasmtime::Trap>(),
        Some(&wasmtime::Trap::OutOfFuel)
    );
    assert!(!h.store.has_pending_exception());
    let counts = h.counts(i32::MIN);
    assert_eq!(counts.0, 1);
    assert_eq!(
        counts.2, 1,
        "trapped invocation remains rooted until real host recovery"
    );
    h.store.set_fuel(1_000_000).unwrap();
    h.core
        .get_func(&mut h.store, "async-scheduler-recover")
        .unwrap()
        .call_rooted(&mut h.store, &[], &mut [])
        .unwrap();
    assert!(!h.store.has_pending_exception());
    assert_eq!(
        h.enter(3),
        2,
        "real runtime recovery must restore pre-turn caller selection"
    );
    assert_eq!(h.enter(2), 3);
    assert_eq!(h.status("trapped"), 2);
    assert!(!h.run(i32::MIN));
    assert_eq!(h.counts(i32::MIN), (0, 0, 0));
    assert_eq!(h.counts(2), (0, 0, 0));
    assert_eq!(
        h.number("trace"),
        112,
        "recovery cannot replay either trapped or cleanup source effects"
    );
    assert_eq!(h.enter(0), 2);
}


#[test]
fn owned_result_leases_preserve_all_invocation_bits_without_aliasing() {
    // This is the actual private Runtime registry, without a WIT provider.
    // Its source-less completions still belong to distinct canonical scopes.
    let mut h = Harness::with_artifact(Some("owned-runtime-contexts"));
    let keys = [0, 1, 2, i32::MIN, i32::MIN + 1, i32::MAX, -1];
    let futures = keys.map(|key| {
        h.enter(key);
        h.value("future-owned-pending-new", &[])
    });
    assert_eq!(h.enter(17), -1);
    h.store.gc(None).unwrap();
    for (index, key) in keys.into_iter().enumerate() {
        assert_eq!(h.integer("async-owned-result-cancel-invocation", &[Val::I32(key)]), 1);
        for (other, value) in futures.iter().enumerate() {
            assert_eq!(h.integer("future-status", &[value.clone()]), if other <= index { 3 } else { 0 },
                "cancelling key {key} must not alias key {}", keys[other]);
        }
    }
    let mut observed = [Val::I64(-1)];
    h.core.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap()
        .call_rooted(&mut h.store, &[], &mut observed).unwrap();
    assert_eq!(observed[0].unwrap_i64() as u64, (keys.len() as u64) << 32);
    // Vacant slots are reused even when the key carries its high bit.
    for _ in 0..64 {
        h.enter(i32::MIN + 1);
        let future = h.value("future-owned-pending-new", &[]);
        assert_eq!(h.integer("async-owned-result-cancel-invocation", &[Val::I32(i32::MIN + 1)]), 1);
        assert_eq!(h.integer("future-status", &[future]), 3);
    }
    h.core.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap()
        .call_rooted(&mut h.store, &[], &mut observed).unwrap();
    assert_eq!(observed[0].unwrap_i64() as u64, (keys.len() as u64) << 32);
    assert_eq!(h.enter(0), i32::MIN + 1);
}


fn owned_pending_factory() -> Vec<u8> {
    use wasm_encoder as e;
    let value = e::ValType::Ref(e::RefType::EQREF);
    let mut types = runtime_abi::prelude();
    types.ty().function([], [value]);
    types.ty().function([value, e::ValType::Ref(e::RefType { nullable: false,
        heap_type: e::HeapType::Concrete(3 /* Runtime INVOKE in the shared prelude */) }), e::ValType::I32, e::ValType::I32], [value]);
    types.ty().function([], [value]);
    let mut imports = e::ImportSection::new();
    imports.import("suss.bindings.runtime", "future-owned-pending-new", e::EntityType::Function(runtime_abi::TYPE_COUNT));
    imports.import("suss.runtime", "closure-new", e::EntityType::Function(runtime_abi::TYPE_COUNT + 1));
    let mut functions = e::FunctionSection::new();
    functions.function(3 /* Runtime INVOKE in the shared prelude */).function(runtime_abi::TYPE_COUNT + 2);
    let mut code = e::CodeSection::new();
    let mut call = e::Function::new([]);
    call.instruction(&e::Instruction::Call(0)).instruction(&e::Instruction::End);
    code.function(&call);
    let mut make = e::Function::new([]);
    make.instruction(&e::Instruction::RefNull(e::RefType::EQREF.heap_type))
        .instruction(&e::Instruction::RefFunc(2)).instruction(&e::Instruction::I32Const(0))
        .instruction(&e::Instruction::I32Const(0)).instruction(&e::Instruction::Call(1))
        .instruction(&e::Instruction::End);
    code.function(&make);
    let mut exports = e::ExportSection::new(); exports.export("make", e::ExportKind::Func, 3);
    let mut elements = e::ElementSection::new();
    elements.declared(e::Elements::Functions(std::borrow::Cow::Borrowed(&[2])));
    let mut module = e::Module::new();
    module.section(&types).section(&imports).section(&functions).section(&exports).section(&elements).section(&code);
    module.finish()
}

#[test]
fn owned_completion_created_during_cancelled_finally_remains_owned_until_terminal() {
    // Exercise real compiled source callbacks and the actual private registry.
    // No WIT/provider is represented by this raw pending completion.
    let mut h = Harness::with_artifact(Some("owned-runtime-finally"));
    h.source("(def owned-maker nil) (def held nil) (def dependency (suss.internal.async/pending)) (def cleanup-input (suss.internal.async/pending))");
    let bytes = owned_pending_factory();
    use sha2::{Digest, Sha256};
    println!("artifact=owned-pending-factory bytes={} sha256={:x}", bytes.len(), Sha256::digest(&bytes));
    if let Some(path) = std::env::var_os("SUSS_RUNTIME_OWNED_ARTIFACT_DIR") {
        std::fs::write(std::path::PathBuf::from(path).join("owned-pending-factory.wasm"), &bytes).unwrap();
    }
    let factory_module = Module::new(h.store.engine(), bytes).unwrap();
    let factory = h.linker.instantiate(&mut h.store, &factory_module).unwrap();
    let mut maker = [Val::null_any_ref()];
    factory.get_func(&mut h.store, "make").unwrap().call_rooted(&mut h.store, &[], &mut maker).unwrap();
    let global = h.environment.resolve(Phase::Runtime, &suss_reader::Symbol::parse("owned-maker"), 0..0).unwrap().global().clone();
    let cell = h.linker.rooted_get(&mut h.store, global.import_module(), &global.import_name()).unwrap().into_global().unwrap().get(&mut h.store).to_rooted(&mut h.store).unwrap();
    h.linker.rooted_get(&mut h.store, "suss.runtime", "binding-set").unwrap().into_func().unwrap().call_rooted(&mut h.store, &[cell, maker[0].clone()], &mut []).unwrap();
    h.enter(7);
    h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (def held (owned-maker)) (suss.async/await* cleanup-input)))))");
    h.enter(17);
    assert!(h.run(7));
    assert_eq!(h.cancel(7), 1);
    assert!(h.run(7));
    let held = h.source("held");
    assert_eq!(h.integer("future-status", &[held.clone()]), 0, "new cleanup work survives the consumed cancellation latch");
    assert!(!h.run(7));
    h.store.gc(None).unwrap();
    let input = h.source("cleanup-input");
    let nil = h.value("nil", &[]);
    assert_eq!(h.integer("future-resolve", &[input, nil]), 1);
    assert!(h.run(7));
    let parent = h.source("parent");
    assert_eq!(h.integer("future-status", &[parent]), 3);
    assert_eq!(h.integer("future-status", &[held]), 3,
        "unclaimed cleanup work is cancelled when its source owner becomes terminal");
    let mut result = [Val::I64(-1)];
    h.core.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap().call_rooted(&mut h.store, &[], &mut result).unwrap();
    assert_eq!(result[0].unwrap_i64() as u64, 1u64 << 32, "one retained slot, no live lease");
}

#[test]
fn reading_a_pending_owned_future_preserves_the_producer_lease() {
    let mut h = Harness::new();
    let future = h.value("future-owned-pending-new", &[]);
    let owner = std::slice::from_ref(&future);
    h.checked_language_error("future-result", owner);
    assert_eq!(h.integer("async-owned-result-owned", owner), 1);
    let pack = h.source("(array 42 (fn [] nil))");
    let pack = pack.unwrap_anyref().unwrap().rooted_struct(&mut h.store).unwrap().unwrap()
        .rooted_field(&mut h.store, 0).unwrap();
    assert_eq!(h.integer("future-owned-resolve", &[future.clone(), pack]), 1);
    assert_eq!(h.integer("future-status", owner), 1);
    h.value("future-result", owner);
}

#[test]
fn interrupted_publication_wakes_its_scope_even_when_another_scope_is_ready() {
    let mut h = Harness::new();
    h.enter(1);
    let gate = h.source("(def gate (suss.internal.async/pending)) gate");
    let waiter = h.source("(suss.async/future* (suss.async/await* gate))");
    assert!(h.run(1));
    h.enter(2);
    let other = h.source("(suss.async/future* 7)");
    let resolve = h.function("future-resolve");
    let args = [gate, Val::null_any_ref()];
    // Retry only until the first budget that commits the outcome. At that
    // boundary the waiting task still needs a refresh to enter the queue.
    for budget in 1..=32768 {
        h.store.set_fuel(budget).unwrap();
        let error = resolve.call_rooted(&mut h.store, &args, &mut [Val::I32(0)]).unwrap_err();
        assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::OutOfFuel));
        if h.integer("future-status", &args[..1]) == 1 {
            assert_eq!(h.counts(1).1, 0);
            assert!(h.run(1));
            assert_eq!(h.integer("future-status", &[waiter]), 1);
            assert_eq!(h.integer("future-status", &[other]), 0);
            assert!(h.run(2));
            return;
        }
    }
    panic!("no interrupted publication");
}
