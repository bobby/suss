//! Independent generated Rust resources across actual canonical component calls.
#![cfg(not(target_family = "wasm"))]
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasm_encoder::{
    Alias, ComponentAliasSection, ComponentExportKind as Kind, ComponentExportSection,
    ComponentInstanceSection, ComponentSectionId, RawSection,
};
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Instance, Linker, ResourceAny, Val},
};

const PROVIDER: &str = "fixture:rust-resources/provider@0.1.0";
#[path = "support/canonical_stats.rs"]
mod canonical_stats;
fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
fn composed(rust: &[u8], suss: &[u8]) -> Vec<u8> {
    let mut outer = wasm_encoder::Component::new();
    for data in [rust, suss] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component as u8,
            data,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [] as [(&str, Kind, u32); 0]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: Kind::Instance,
        name: PROVIDER,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(PROVIDER, Kind::Instance, 1)]);
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("rust", Kind::Instance, 0, None);
    exports.export("suss", Kind::Instance, 2, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}

struct Fixture {
    store: Store<()>,
    instance: Instance,
    canonical: Option<wasmtime::component::TypedFunc<(), (u64,)>>,
}
impl Fixture {
    fn new(observe: bool) -> Self {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/wit-resource-rust");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        for (name, expected) in manifest["source_hashes"].as_object().unwrap() {
            assert_eq!(
                sha(&std::fs::read(root.join(name)).unwrap()),
                expected.as_str().unwrap(),
                "unrecorded fixture source change: {name}"
            );
        }
        let checked = std::fs::read(root.join("provider.wasm")).unwrap();
        assert_eq!(
            sha(&checked),
            manifest["component_sha256"].as_str().unwrap()
        );
        let rust = std::env::var_os("SUSS_WIT_RUST_RESOURCE_COMPONENT")
            .map(|path| std::fs::read(path).unwrap())
            .unwrap_or(checked);
        let mappings = [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("[static]counter.echo", "echo"),
            ("[constructor]other", "open-other"),
            ("relay", "relay"),
            ("consume", "consume"),
            ("consume-error", "consume-error"),
            ("checked", "checked"),
            ("pair", "pair"),
            ("mixed", "mixed"),
            ("borrow-pair", "borrow-pair"),
            ("consume-bundle", "consume-bundle"),
            ("statistics", "statistics"),
            ("trap", "trap"),
        ];
        let names = [
            "scoped",
            "retain",
            "echo-value",
            "read-saved",
            "relay-saved",
            "close-saved",
            "invalid-later",
            "valid-checked",
            "valid-pair",
            "valid-mixed",
            "repeated-borrow",
            "duplicate-owner",
            "own-borrow-conflict",
            "wrong-type",
            "nested",
            "typed-error",
            "store",
            "take",
            "borrow-call",
            "borrow-expired",
            "trap-caught",
        ];
        let suss = compile_file_with_options(
            &root.join("app.sus"),
            &root.join("api.wit"),
            Some("suss-consumer"),
            &[],
            &AotOptions {
                imports: mappings
                    .into_iter()
                    .map(|(path, name)| {
                        (
                            format!("{PROVIDER}#{path}"),
                            Symbol::namespaced("fixture.host", name),
                        )
                    })
                    .collect(),
                exports: names
                    .into_iter()
                    .map(|name| (name.into(), Symbol::namespaced("fixture.resources", name)))
                    .collect(),
                ..Default::default()
            },
        )
        .unwrap();
        let instrumented;
        let selected = if observe {
            instrumented = canonical_stats::instrument(&suss);
            &instrumented
        } else {
            &suss
        };
        let bytes = composed(&rust, selected);
        println!(
            "resource guest observed={observe}; rust={} suss={} composed={}",
            sha(&rust),
            sha(selected),
            sha(&bytes)
        );
        if let Some(directory) = std::env::var_os("SUSS_WIT_RESOURCE_ARTIFACT_DIR") {
            let directory = std::path::PathBuf::from(directory).join(if observe {
                "observed"
            } else {
                "original"
            });
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("suss.wasm"), selected).unwrap();
            std::fs::write(directory.join("composed.wasm"), &bytes).unwrap();
        }
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .gc_heap_initial_size(8 * 1024 * 1024)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model(true)
            .wasm_component_model_implements(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        let engine = Engine::new(&config).unwrap();
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(component.component_type().imports(&engine).count(), 0);
        let mut store = Store::new(&engine, ());
        store.set_fuel(100_000_000).unwrap();
        let instance = Linker::new(&engine)
            .instantiate(&mut store, &component)
            .unwrap();
        let canonical = observe.then(|| {
            let source = instance.get_export_index(&mut store, None, "suss").unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&source), "canonical-stats")
                .unwrap();
            instance
                .get_typed_func::<(), (u64,)>(&mut store, index)
                .unwrap()
        });
        let mut fixture = Self {
            store,
            instance,
            canonical,
        };
        fixture.check_canonical();
        fixture
    }
    fn call(&mut self, direct: bool, name: &str, args: &[Val]) -> Val {
        self.store.set_fuel(100_000_000).unwrap();
        let outer = self
            .instance
            .get_export_index(&mut self.store, None, if direct { "rust" } else { "suss" })
            .unwrap();
        let container = if direct {
            self.instance
                .get_export_index(&mut self.store, Some(&outer), PROVIDER)
                .unwrap()
        } else {
            outer
        };
        let index = self
            .instance
            .get_export_index(&mut self.store, Some(&container), name)
            .unwrap();
        let function = self.instance.get_func(&mut self.store, index).unwrap();
        let mut result = [Val::Bool(false)];
        function
            .call(&mut self.store, args, &mut result)
            .unwrap_or_else(|error| panic!("direct={direct} {name}: {error:?}"));
        self.check_canonical();
        result.into_iter().next().unwrap()
    }
    fn source(&mut self, name: &str, args: &[Val]) -> Val {
        self.call(false, name, args)
    }
    fn direct(&mut self, name: &str, args: &[Val]) -> Val {
        self.call(true, name, args)
    }
    fn stats(&mut self) -> Stats {
        let Val::Record(fields) = self.direct("statistics", &[]) else {
            panic!("stats schema")
        };
        let mut fields: std::collections::BTreeMap<_, _> = fields.into_iter().collect();
        let calls = u32_value(fields.remove("calls").unwrap());
        let opened = u32_value(fields.remove("opened").unwrap());
        let dropped = u32_value(fields.remove("dropped").unwrap());
        let live = u32_value(fields.remove("live").unwrap());
        let Val::List(order) = fields.remove("drop-order").unwrap() else {
            panic!("drop-order schema")
        };
        assert!(fields.is_empty());
        Stats {
            calls,
            opened,
            dropped,
            live,
            drop_order: order.into_iter().map(u32_value).collect(),
        }
    }
    fn gc(&mut self) {
        self.store.gc(None).unwrap();
        self.check_canonical();
    }
    fn drop_owner(&mut self, owner: ResourceAny) {
        self.store.set_fuel(100_000_000).unwrap();
        owner.resource_drop(&mut self.store).unwrap();
        self.check_canonical();
    }
    fn expect_trap_and_retire(mut self) {
        self.store.set_fuel(100_000_000).unwrap();
        let source = self
            .instance
            .get_export_index(&mut self.store, None, "suss")
            .unwrap();
        let index = self
            .instance
            .get_export_index(&mut self.store, Some(&source), "trap-caught")
            .unwrap();
        let function = self.instance.get_func(&mut self.store, index).unwrap();
        let error = function
            .call(&mut self.store, &[], &mut [Val::Bool(false)])
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<wasmtime::Trap>(),
            Some(&wasmtime::Trap::UnreachableCodeReached),
            "canonical trap became a language value: {error:?}"
        );
        // A canonical trap retires this Store. No post-trap resource/allocator
        // probe or source recovery is claimed; consuming self enforces that.
        drop(self);
    }
    fn check_canonical(&mut self) {
        if let Some(observer) = &self.canonical {
            self.store.set_fuel(100_000_000).unwrap();
            assert_eq!(
                observer.call(&mut self.store, ()).unwrap().0,
                0,
                "live Suss canonical blocks/bytes must return to zero"
            );
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
struct Stats {
    calls: u32,
    opened: u32,
    dropped: u32,
    live: u32,
    drop_order: Vec<u32>,
}
fn u32_value(value: Val) -> u32 {
    if let Val::U32(v) = value {
        v
    } else {
        panic!("u32: {value:?}")
    }
}
fn owner(value: Val) -> ResourceAny {
    if let Val::Resource(v) = value {
        v
    } else {
        panic!("owner: {value:?}")
    }
}
fn ok(value: u64) -> Val {
    Val::Result(Ok(Some(Box::new(Val::U64(value)))))
}
fn scope_error() -> Val {
    Val::Result(Err(Some(Box::new(Val::String("scope".into())))))
}

#[test]
fn generated_rust_resource_guest_preserves_identity_ownership_and_cleanup() {
    run_corpus(false);
    run_corpus(true);
}
fn run_corpus(observe: bool) {
    let mut f = Fixture::new(observe);
    assert_eq!(
        f.stats(),
        Stats {
            calls: 0,
            opened: 0,
            dropped: 0,
            live: 0,
            drop_order: vec![]
        }
    );
    let value = 9_007_199_254_740_993;
    let direct = owner(f.direct("[constructor]counter", &[Val::U64(value)]));
    assert_eq!(
        f.direct("[method]counter.read", &[Val::Resource(direct)]),
        Val::U64(value)
    );
    assert_eq!(
        f.direct("[static]counter.echo", &[Val::U64(u64::MAX)]),
        Val::U64(u64::MAX)
    );
    f.drop_owner(direct);
    assert_eq!(f.stats().live, 0);

    assert_eq!(
        f.source("valid-checked", &[Val::U64(u64::MAX)]),
        Val::U64(u64::MAX)
    );
    assert_eq!(
        f.source("echo-value", &[Val::U64(u64::MAX)]),
        Val::U64(u64::MAX)
    );
    assert_eq!(
        f.source("valid-pair", &[Val::U64(value), Val::U64(u64::MAX)]),
        Val::Tuple(vec![Val::U64(value), Val::U64(u64::MAX)])
    );
    assert_eq!(
        f.source("valid-mixed", &[Val::U64(value), Val::U64(u64::MAX)]),
        Val::U64(value ^ u64::MAX)
    );
    let id = u32_value(f.source("retain", &[Val::U64(u64::MAX)]));
    f.gc();
    assert_eq!(f.source("read-saved", &[]), Val::U64(u64::MAX));
    assert_eq!(
        f.source("repeated-borrow", &[]),
        Val::Tuple(vec![Val::U32(id), Val::U32(id)])
    );
    for name in ["invalid-later", "duplicate-owner", "own-borrow-conflict"] {
        let before = f.stats();
        assert_eq!(f.source(name, &[]), Val::Bool(true), "{name}");
        assert_eq!(
            f.stats(),
            before,
            "{name} reached guest effects or lost ownership"
        );
        f.gc();
        assert_eq!(f.source("read-saved", &[]), Val::U64(u64::MAX));
    }
    assert_eq!(
        f.source("relay-saved", &[]),
        Val::Tuple(vec![Val::U32(id), Val::Bool(true)])
    );
    f.gc();
    assert_eq!(f.source("read-saved", &[]), Val::U64(u64::MAX));
    let before = f.stats();
    assert_eq!(f.source("close-saved", &[]), Val::Bool(true));
    let after = f.stats();
    assert_eq!(after.calls, before.calls, "closed alias reached Rust");
    assert_eq!(after.dropped, before.dropped + 1);
    assert_eq!(after.live, 0);
    let before = f.stats();
    assert_eq!(f.source("wrong-type", &[]), Val::Bool(true));
    let after = f.stats();
    assert_eq!(
        after.calls,
        before.calls + 1,
        "only the other constructor may run"
    );
    assert_eq!(after.opened, before.opened + 1);
    assert_eq!(after.dropped, before.dropped + 1);
    assert_eq!(after.live, 0);
    assert_eq!(
        f.source("nested", &[Val::U64(value), Val::U64(u64::MAX)]),
        Val::List(vec![Val::U64(value), Val::U64(u64::MAX)])
    );
    assert_eq!(f.stats().live, 0);
    assert_eq!(
        f.source("typed-error", &[Val::U64(u64::MAX)]),
        Val::Result(Err(Some(Box::new(Val::String(format!(
            "typed {}",
            u64::MAX
        ))))))
    );
    assert_eq!(f.stats().live, 0);

    let direct = owner(f.direct("[constructor]counter", &[Val::U64(value)]));
    let id = f.direct("[method]counter.identity", &[Val::Resource(direct)]);
    assert_eq!(f.source("store", &[Val::Resource(direct)]), id);
    f.gc();
    assert_eq!(f.source("read-saved", &[]), Val::U64(value));
    let returned = owner(f.source("take", &[]));
    assert_eq!(
        f.direct("[method]counter.identity", &[Val::Resource(returned)]),
        id
    );
    assert_eq!(
        f.direct("[method]counter.read", &[Val::Resource(returned)]),
        Val::U64(value)
    );
    f.drop_owner(returned);
    let borrowed = owner(f.direct("[constructor]counter", &[Val::U64(value)]));
    for _ in 0..2 {
        assert_eq!(
            f.source("borrow-call", &[Val::Resource(borrowed)]),
            Val::Tuple(vec![Val::U64(value), Val::Bool(true)])
        );
        f.gc();
        let before = f.stats();
        assert_eq!(f.source("borrow-expired", &[]), Val::Bool(true));
        assert_eq!(f.stats(), before, "expired borrow reached guest");
    }
    f.drop_owner(borrowed);
    assert_eq!(f.stats().live, 0);

    let before = f.stats();
    let mut calls = 0;
    for i in 0..10_000 {
        let value = [0, value, u64::MAX][i % 3];
        let fail = i % 3 == 0;
        assert_eq!(
            f.source("scoped", &[Val::U64(value), Val::Bool(fail)]),
            if fail { scope_error() } else { ok(value) },
            "operation {i}"
        );
        calls += if fail { 2 } else { 3 };
        if i % 1000 == 0 {
            f.gc();
        }
    }
    f.gc();
    let after = f.stats();
    assert_eq!(after.calls, before.calls + calls);
    assert_eq!(after.opened, before.opened + 20_000);
    assert_eq!(after.dropped, before.dropped + 20_000);
    assert_eq!(after.live, 0);
    for (i, pair) in after.drop_order[before.drop_order.len()..]
        .chunks_exact(2)
        .enumerate()
    {
        let first = before.opened + (i as u32 * 2) + 1;
        assert_eq!(pair, [first + 1, first], "scope destructor order {i}");
    }
    f.expect_trap_and_retire();
    println!(
        "PASS independent Rust resource identity, transfer-before-effects, borrows, typed errors, GC and10000 normal/exceptional scopes; canonical trap retires Store; no outer imports"
    );
}
