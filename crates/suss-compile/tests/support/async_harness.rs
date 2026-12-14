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

#[allow(dead_code)]
struct Harness {
    store: Store<()>,
    core: Instance,
    runtime: Instance,
    linker: Linker<()>,
    environment: Environment,
    cells: BTreeSet<(String, String)>,
}
#[allow(dead_code)]
impl Harness {
    fn new() -> Self {
        Self::with_artifact(None)
    }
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
        static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
        let bytes = BYTES.get_or_init(runtime_abi::module);
        if let Some(name) = artifact {
            use sha2::{Digest, Sha256};
            println!(
                "artifact={name} bytes={} sha256={:x}",
                bytes.len(),
                Sha256::digest(&bytes)
            );
            if let Some(path) = std::env::var_os("SUSS_RUNTIME_OWNED_ARTIFACT_DIR") {
                std::fs::create_dir_all(&path).unwrap();
                std::fs::write(
                    std::path::PathBuf::from(path).join(format!("{name}.wasm")),
                    &bytes,
                )
                .unwrap();
            }
        }
        static RUNTIME: OnceLock<Module> = OnceLock::new();
        let module = RUNTIME.get_or_init(|| {
            runtime_abi::verify_artifact(bytes, &runtime_abi::Manifest::default()).unwrap();
            Module::new(engine, bytes).unwrap()
        });
        let runtime = Instance::new(&mut store, module, &[]).unwrap();
        let mut linker = Linker::new(engine);
        linker
            .instance(&mut store, "suss.runtime", runtime)
            .unwrap();
        static BINDINGS: OnceLock<portable::core_bindings::CoreBindings> = OnceLock::new();
        let bindings =
            BINDINGS.get_or_init(|| portable::core_bindings::compile(Phase::Runtime).unwrap());
        static CORE: OnceLock<Module> = OnceLock::new();
        let core = CORE.get_or_init(|| {
            runtime_abi::verify_artifact(&bindings.wasm, &runtime_abi::Manifest::default())
                .unwrap();
            Module::new(engine, &bindings.wasm).unwrap()
        });
        let instance = linker.instantiate(&mut store, core).unwrap();
        linker
            .instance(&mut store, "suss.bindings.runtime", instance)
            .unwrap();
        let mut cells = BTreeSet::new();
        for identity in &bindings.cells {
            cells.insert((identity.import_module().to_owned(), identity.import_name()));
        }
        Self {
            store,
            core: instance,
            runtime,
            linker,
            environment: Environment::default(),
            cells,
        }
    }
    fn function(&mut self, name: &str) -> wasmtime::Func {
        self.core
            .get_func(&mut self.store, name)
            .or_else(|| {
                self.linker
                    .get(&mut self.store, "suss.runtime", name)
                    .ok()?
                    .into_func()
            })
            .unwrap()
    }
    fn value(&mut self, name: &str, args: &[Val]) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::null_any_ref()];
        self.function(name)
            .call(&mut self.store, args, &mut result)
            .unwrap();
        result[0].clone()
    }
    fn integer(&mut self, name: &str, args: &[Val]) -> i32 {
        self.store.set_fuel(1_000_000).unwrap();
        let mut result = [Val::I32(-1)];
        self.function(name)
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
        self.core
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
    fn checked_language_error(&mut self, name: &str, args: &[Val]) {
        self.store.set_fuel(1_000_000).unwrap();
        let error = self
            .function(name)
            .call(&mut self.store, args, &mut [Val::null_any_ref()])
            .expect_err("runtime operation must reject this state");
        assert!(
            error.is::<wasmtime::ThrownException>(),
            "runtime API {name}: {error:#}"
        );
        assert!(
            !error.is::<wasmtime::Trap>(),
            "runtime API {name}: {error:#}"
        );
        let exception = self
            .store
            .take_pending_exception()
            .expect("checked language exception payload");
        let tag = exception.tag(&mut self.store).unwrap();
        let expected = self
            .runtime
            .get_tag(&mut self.store, "language-exception")
            .unwrap();
        assert!(wasmtime::Tag::eq(&tag, &expected, &self.store));
        let payload = exception.field(&mut self.store, 0).unwrap();
        assert_eq!(self.integer("language-error-is", &[payload]), 1);
        assert!(
            self.store.take_pending_exception().is_none(),
            "exception must be consumed before later scheduler calls"
        );
    }
    fn bind(&mut self, name: &str, value: Val) {
        let identity = self
            .environment
            .declare_cell(Phase::Runtime, "test", name)
            .unwrap();
        let cell = self.value("binding-new", &[value]);
        self.link_cell(&identity, cell);
    }
    fn link_cell(&mut self, identity: &portable::resolve::Global, cell: Val) {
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
        self.cells
            .insert((identity.import_module().to_owned(), identity.import_name()));
    }
    fn source(&mut self, source: &str) -> Val {
        self.store.set_fuel(1_000_000).unwrap();
        let prepared =
            portable::prepare_fragment(source, &self.environment, Phase::Runtime).unwrap();
        for identity in &prepared.cells {
            let key = (identity.import_module().to_owned(), identity.import_name());
            if !self.cells.contains(&key) {
                let cell = self.value("binding-unbound", &[]);
                self.link_cell(identity, cell);
            }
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
    fn turn(&mut self) {
        self.store.set_fuel(1_000_000).unwrap();
        assert_eq!(self.integer("async-scheduler-run-one", &[]), 1);
    }
    fn scheduler_counts(&mut self) -> (i32, i32) {
        let mut result = [Val::I32(-1), Val::I32(-1)];
        self.core
            .get_func(&mut self.store, "async-scheduler-counts")
            .unwrap()
            .call(&mut self.store, &[], &mut result)
            .unwrap();
        (result[0].unwrap_i32(), result[1].unwrap_i32())
    }
    fn ready_number(&mut self, future: &Val) -> i64 {
        assert_eq!(self.integer("future-status", &[future.clone()]), 1);
        let result = self.value("future-result", &[future.clone()]);
        long_value(&mut self.store, &result)
    }
}

/// A runtime value that must be a long, as Clojure's integer arithmetic gives.
fn long_value(store: &mut Store<()>, value: &Val) -> i64 {
    match suss_compile::portable_session::runtime_number(store, value).unwrap() {
        Some(suss_compile::portable_session::RuntimeNumber::Long(value)) => value,
        other => panic!("expected a long, observed {other:?}"),
    }
}

#[allow(dead_code)]
impl Harness {
    fn number(&mut self, source: &str) -> i64 {
        let value = self.source(source);
        long_value(&mut self.store, &value)
    }
    fn status(&mut self, source: &str) -> i32 {
        let value = self.source(source);
        self.integer("future-status", &[value])
    }
}
