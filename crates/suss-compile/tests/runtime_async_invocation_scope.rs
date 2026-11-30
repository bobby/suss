//! Invocation-scoped scheduler isolation using real portable source fragments.
//! Raw runtime/core bindings only: no bootstrap or Session private handles.
use std::{collections::BTreeSet, sync::OnceLock};

use suss_compile::{
    portable::{
        self,
        resolve::{Environment, Phase},
    },
    runtime_abi,
};
use wasmtime::{
    Config, Engine, Global, GlobalType, Instance, Linker, Module, Mutability, RefType, Store, Val,
    ValType,
};

struct Harness {
    store: Store<()>,
    runtime: Instance,
    linker: Linker<()>,
    environment: Environment,
    cells: BTreeSet<(String, String)>,
}
impl Harness {
    fn new() -> Self { Self::with_artifact(None) }
    fn with_artifact(artifact: Option<&str>) -> Self {
        static ENGINE: OnceLock<Engine> = OnceLock::new();
        let engine = ENGINE.get_or_init(|| {
            let mut config = Config::new();
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .consume_fuel(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&config).unwrap()
        });
        let mut store = Store::new(engine, ());
        store.set_fuel(1_000_000).unwrap();
        let bytes = runtime_abi::module();
        if let Some(name) = artifact {
            use sha2::{Digest, Sha256};
            println!("artifact={name} bytes={} sha256={:x}", bytes.len(), Sha256::digest(&bytes));
            if let Some(path) = std::env::var_os("SUSS_RUNTIME_OWNED_ARTIFACT_DIR") {
                std::fs::create_dir_all(&path).unwrap();
                std::fs::write(std::path::PathBuf::from(path).join(format!("{name}.wasm")), &bytes).unwrap();
            }
        }
        runtime_abi::verify_artifact(&bytes, &runtime_abi::Manifest::default()).unwrap();
        let runtime = Instance::new(&mut store, &Module::new(engine, bytes).unwrap(), &[]).unwrap();
        let mut linker = Linker::new(engine);
        linker
            .instance(&mut store, "suss.runtime", runtime)
            .unwrap();
        let bindings = portable::core_bindings::compile(Phase::Runtime).unwrap();
        runtime_abi::verify_artifact(&bindings.wasm, &runtime_abi::Manifest::default()).unwrap();
        let instance = linker
            .instantiate(&mut store, &Module::new(engine, bindings.wasm).unwrap())
            .unwrap();
        let mut cells = BTreeSet::new();
        for identity in bindings.cells {
            let global = instance
                .get_global(&mut store, &identity.import_name())
                .unwrap();
            linker
                .define(
                    &store,
                    identity.import_module(),
                    &identity.import_name(),
                    global,
                )
                .unwrap();
            cells.insert((identity.import_module().to_owned(), identity.import_name()));
        }
        Self {
            store,
            runtime,
            linker,
            environment: Environment::default(),
            cells,
        }
    }
    fn value(&mut self, name: &str, args: &[Val]) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::null_any_ref()];
        self.runtime
            .get_func(&mut self.store, name)
            .unwrap()
            .call(&mut self.store, args, &mut result)
            .unwrap();
        result[0].clone()
    }
    fn integer(&mut self, name: &str, args: &[Val]) -> i32 {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::I32(-1)];
        self.runtime
            .get_func(&mut self.store, name)
            .unwrap()
            .call(&mut self.store, args, &mut result)
            .unwrap();
        result[0].unwrap_i32()
    }
    fn enter(&mut self, key: i32) -> i32 {
        self.integer("async-enter-invocation", &[Val::I32(key)])
    }
    fn run(&mut self, key: i32) -> bool {
        match self.integer("async-run-invocation", &[Val::I32(key)]) {
            0 => false,
            1 => true,
            other => panic!("invalid scheduler result {other}"),
        }
    }
    fn cancel(&mut self, key: i32) -> i32 {
        self.integer("async-cancel-invocation", &[Val::I32(key)])
    }
    fn counts(&mut self, key: i32) -> (i32, i32, i32) {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::I32(-1), Val::I32(-1), Val::I32(-1)];
        self.runtime
            .get_func(&mut self.store, "async-invocation-counts")
            .unwrap()
            .call(&mut self.store, &[Val::I32(key)], &mut result)
            .unwrap();
        (
            result[0].unwrap_i32(),
            result[1].unwrap_i32(),
            result[2].unwrap_i32(),
        )
    }
    fn source(&mut self, source: &str) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let prepared =
            portable::prepare_fragment(source, &self.environment, Phase::Runtime).unwrap();
        for identity in &prepared.cells {
            let key = (identity.import_module().to_owned(), identity.import_name());
            if self.cells.contains(&key) {
                continue;
            }
            let cell = self.value("binding-unbound", &[]);
            let ty = cell
                .unwrap_anyref()
                .unwrap()
                .as_struct(&self.store)
                .unwrap()
                .unwrap()
                .ty(&self.store)
                .unwrap();
            let global = Global::new(
                &mut self.store,
                GlobalType::new(
                    ValType::Ref(RefType::new(false, ty.into())),
                    Mutability::Const,
                ),
                cell,
            )
            .unwrap();
            self.linker
                .define(
                    &self.store,
                    identity.import_module(),
                    &identity.import_name(),
                    global,
                )
                .unwrap();
            self.cells.insert(key);
        }
        let module = Module::new(self.store.engine(), prepared.wasm).unwrap();
        let instance = self.linker.instantiate(&mut self.store, &module).unwrap();
        let mut result = [Val::null_any_ref()];
        instance
            .get_func(&mut self.store, "eval")
            .unwrap()
            .call(&mut self.store, &[], &mut result)
            .unwrap();
        self.environment = prepared.environment;
        result[0].clone()
    }
    /// A long, as Clojure's integer values are.
    fn number(&mut self, source: &str) -> i64 {
        let value = self.source(source);
        match suss_compile::portable_session::runtime_number(&mut self.store, &value).unwrap() {
            Some(suss_compile::portable_session::RuntimeNumber::Long(value)) => value,
            other => panic!("expected a long, observed {other:?}"),
        }
    }
    fn status(&mut self, source: &str) -> i32 {
        let value = self.source(source);
        self.integer("future-status", &[value])
    }
}

#[test]
fn invocation_scope_zero_initializer_is_untouched_by_pump_and_cancel_of_one_and_two() {
    let mut h = Harness::new();
    h.source("(def zero 0) (def one 0) (def two 0) (def clean-one 0) (def clean-two 0) (def initializer (suss.async/future* (set! zero (+ zero 1))))");
    let zero = h.counts(0);
    assert_eq!(zero, (1, 1, 0));
    assert_eq!(h.enter(1), 0);
    h.source("(def dep-one (suss.internal.async/pending)) (def task-one (suss.async/future* (try (set! one (+ one 1)) (suss.async/await* dep-one) (finally (set! clean-one (+ clean-one 1))))))");
    assert_eq!(h.enter(2), 1);
    h.source("(def dep-two (suss.internal.async/pending)) (def task-two (suss.async/future* (try (set! two (+ two 1)) (suss.async/await* dep-two) (finally (set! clean-two (+ clean-two 1))))))");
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
    h.source("(def trace 0) (def initializer (suss.async/future* (set! trace (+ trace 1000))))");
    let keys = [1, i32::MIN, i32::MIN + 1, -1];
    for (index, key) in keys.iter().copied().enumerate() {
        assert_eq!(h.enter(key), 0, "enter returns the exact previous key");
        h.source(&format!(
            "(def task-{index} (suss.async/future* (set! trace (+ trace {}))))",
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
    h.source("(def dependency (suss.internal.async/pending)) (def parent (suss.async/future* (try (set! trace (+ trace 1)) (set! child (suss.async/future* (set! trace (+ trace 10)))) (suss.async/await* dependency) (finally (set! cleanup-child (suss.async/future* (set! trace (+ trace 100))))))))");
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
        "(def trapped (suss.async/future* (set! trace (+ trace 1)) ((fn [] (loop [] (recur))))))",
    );
    assert_eq!(h.enter(2), i32::MIN);
    h.store.set_fuel(50_000).unwrap();
    let error = h
        .runtime
        .get_func(&mut h.store, "async-run-invocation")
        .unwrap()
        .call(&mut h.store, &[Val::I32(i32::MIN)], &mut [Val::I32(-1)])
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
    h.runtime
        .get_func(&mut h.store, "async-scheduler-recover")
        .unwrap()
        .call(&mut h.store, &[], &mut [])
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
    h.runtime.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap()
        .call(&mut h.store, &[], &mut observed).unwrap();
    assert_eq!(observed[0].unwrap_i64() as u64, (keys.len() as u64) << 32);
    // Vacant slots are reused even when the key carries its high bit.
    for _ in 0..64 {
        h.enter(i32::MIN + 1);
        let future = h.value("future-owned-pending-new", &[]);
        assert_eq!(h.integer("async-owned-result-cancel-invocation", &[Val::I32(i32::MIN + 1)]), 1);
        assert_eq!(h.integer("future-status", &[future]), 3);
    }
    h.runtime.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap()
        .call(&mut h.store, &[], &mut observed).unwrap();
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
    imports.import("suss.runtime", "future-owned-pending-new", e::EntityType::Function(runtime_abi::TYPE_COUNT));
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
    factory.get_func(&mut h.store, "make").unwrap().call(&mut h.store, &[], &mut maker).unwrap();
    let global = h.environment.resolve(Phase::Runtime, &suss_reader::Symbol::parse("owned-maker"), 0..0).unwrap().global().clone();
    let cell = h.linker.get(&mut h.store, global.import_module(), &global.import_name()).unwrap().into_global().unwrap().get(&mut h.store);
    h.runtime.get_func(&mut h.store, "binding-set").unwrap().call(&mut h.store, &[cell, maker[0].clone()], &mut []).unwrap();
    h.enter(7);
    h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (set! held (owned-maker)) (suss.async/await* cleanup-input)))))");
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
    h.runtime.get_func(&mut h.store, "suss.async.owned-result-stats").unwrap().call(&mut h.store, &[], &mut result).unwrap();
    assert_eq!(result[0].unwrap_i64() as u64, 1u64 << 32, "one retained slot, no live lease");
}
