//! Independent recursive borrowed scopes with no selected Source async imports.
use super::*;
const PROVIDER: &str = "test:incoming-borrow-nested-rust/storage@1.0.0";
const FIXTURE: &str = "../../tests/fixtures/wit-incoming-borrow-zero-rust";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def gates (atom {})) (def finished (atom {}))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn view-owners [view]
 (let [base (into [(:first view) (nth (:pair view) 0)] (:rest view))
       base (if (= (nth (:maybe view) 0) :some) (conj base (nth (:maybe view) 1)) base)]
  (if (= (nth (:outcome view) 0) :ok) (conj base (nth (:outcome view) 1)) base)))
(defn owners [packet]
 (reduce (fn [acc view] (into acc (view-owners view))) [(:anchor packet)]
  (if (= (nth (:payload packet) 0) :some) (nth (:payload packet) 1) [])))
(defn retained [ticket leaf]
 (try [:ok (host/read (nth (get @held ticket) leaf))] (catch :default error [:err "expired"])))
(defn queued [ticket]
 (if-let [gate (get @gates ticket)] (and (false? (get @finished ticket)) (== (suss.internal.async/status gate) 0)) false))
(defn signal [ticket]
 (if-let [gate (get @gates ticket)]
  (let [before (get @finished ticket) accepted (suss.async/resolve! gate true)]
   (when accepted
    (when-not (and (false? before) (false? (get @finished ticket)) (false? (suss.async/resolve! gate false)))
     (throw "Source completion ran inline or changed first outcome"))) accepted) false))
(defn verify [views value id address]
 (doseq [owner views]
  (when-not (and (== value (host/read owner)) (== id (host/identity owner)) (== address (host/address owner)))
   (throw "zero-import recursive physical identity changed"))))
(defn report [packet id address]
 (let [value (:value packet) label (:label packet)
       items (mapv (fn [view] [(:value view) (:label view)])
        (if (= (nth (:payload packet) 0) :some) (nth (:payload packet) 1) []))]
  (-> {:identity id :value value :address address :label label :items items}
   (assoc :label (str label "✓")) (update :items conj [value (str "tail-" label)]))))
(defn work [packet ticket fail source-error]
 (future
  (let [views (owners packet) value (:value packet) label (:label packet)
        id (host/identity (:anchor packet)) address (host/address (:anchor packet)) gate (suss.async/completion)]
   (swap! held assoc ticket views) (swap! finished assoc ticket false) (swap! gates assoc ticket gate)
   (verify views value id address)
   (doseq [owner views]
    (when-not (and (rejected (fn [] (suss.resource/close! owner))) (rejected (fn [] (suss.resource/await-borrows owner))))
     (throw "zero-import incoming view acquired owner authority")))
   (try
    (when-not (true? (await gate)) (throw "Source completion lost first outcome"))
    (swap! finished assoc ticket true)
    (if fail [:err label] (do (when source-error (throw [:source ticket])) [:ok (report packet id address)]))
    (catch :default error (if (= error [:source ticket]) [:err (str "caught-source-" ticket)] (throw error)))
    (finally (verify views value id address) (swap! gates dissoc ticket))))))
(defn run [packet ticket fail source-error] (work packet ticket fail source-error))
(defn run-alt [packet ticket fail source-error] (work packet ticket fail source-error))"#;
fn compile() -> Vec<u8> {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let api = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let prefix = api[..api.find("world rust-provider").unwrap()]
        .lines()
        .filter(|line| !line.contains("inspect:async") && !line.contains("gather:static"))
        .collect::<Vec<_>>()
        .join("\n");
    let schema = prefix
        + "\nworld api {import storage;use storage.{packet,report};export run:async func(packet:packet,ticket:u32,fail:bool,source-error:bool)->result<report,string>;export run-alt:async func(packet:packet,ticket:u32,fail:bool,source-error:bool)->result<report,string>;export retained:func(ticket:u32,leaf:u32)->result<u64,string>;export queued:func(ticket:u32)->bool;export signal:func(ticket:u32)->bool;}";
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: ["run", "run-alt", "retained", "queued", "signal"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("[method]counter.address", "address"),
            ("statistics", "statistics"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{PROVIDER}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut paths = vec![];
    for (key, item) in &resolve.worlds[world].imports {
        match item {
            wit_parser::WorldItem::Interface { id, .. } => {
                for (name, f) in &resolve.interfaces[*id].functions {
                    assert!(!f.kind.is_async());
                    paths.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
            wit_parser::WorldItem::Type { .. } => (),
            _ => panic!("unexpected selected import"),
        }
    }
    paths.sort();
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(paths, mapped);
    let mut exported = vec![];
    let mut pending = 0;
    for (key, item) in &resolve.worlds[world].exports {
        let wit_parser::WorldItem::Function(f) = item else {
            panic!("unexpected selected export")
        };
        if f.kind.is_async() {
            assert!(matches!(
                f.kind,
                wit_parser::FunctionKind::AsyncFreestanding
            ));
            pending += 1;
        }
        exported.push(resolve.name_world_key(key));
    }
    assert_eq!(pending, 2);
    exported.sort();
    let mut mapped = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    mapped.sort();
    assert_eq!(exported, mapped);
    println!(
        "public-file-aot incoming-zero-Rust async-imports=0 complete-imports={paths:?} complete-exports={exported:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn generated_compose(provider: &[u8], source: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .async_(true)
        .params([("ticket", PrimitiveValType::U32)])
        .result(Some(PrimitiveValType::Bool.into()));
    types
        .function()
        .params([] as [(&str, ComponentValType); 0])
        .result(Some(PrimitiveValType::Bool.into()));
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    imports.import("wait", ComponentTypeRef::Func(0));
    imports.import("gate", ComponentTypeRef::Func(1));
    outer.section(&imports);
    for bytes in [provider, source, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(0, [("wait", ComponentExportKind::Func, 0)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    aliases.alias(Alias::InstanceExport {
        instance: 0,
        kind: ComponentExportKind::Instance,
        name: PROVIDER,
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(1, [(PROVIDER, ComponentExportKind::Instance, 1)]);
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    for name in ["run", "run-alt", "retained", "queued", "signal"] {
        aliases.alias(Alias::InstanceExport {
            instance: 2,
            kind: ComponentExportKind::Func,
            name,
        });
    }
    for name in ["counter", "packet", "report"] {
        aliases.alias(Alias::InstanceExport {
            instance: 1,
            kind: ComponentExportKind::Type,
            name,
        });
    }
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        2,
        [
            (PROVIDER, ComponentExportKind::Instance, 1),
            ("counter", ComponentExportKind::Type, 2),
            ("packet", ComponentExportKind::Type, 3),
            ("report", ComponentExportKind::Type, 4),
            ("run", ComponentExportKind::Func, 2),
            ("run-alt", ComponentExportKind::Func, 3),
            ("retained", ComponentExportKind::Func, 4),
            ("queued", ComponentExportKind::Func, 5),
            ("signal", ComponentExportKind::Func, 6),
            ("gate", ComponentExportKind::Func, 1),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("provider-view", ComponentExportKind::Instance, 0, None);
    exports.export("source-view", ComponentExportKind::Instance, 2, None);
    exports.export("consumer-view", ComponentExportKind::Instance, 3, None);
    outer.section(&exports);
    let bytes = outer.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested
                        .push(&bytes[unchecked_range.start as usize..unchecked_range.end as usize]);
                }
                depth += 1
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, vec![provider, source, consumer]);
    bytes
}
fn zero_linker() -> Linker<Arc<Mutex<RustGate>>> {
    let mut linker = Linker::<Arc<Mutex<RustGate>>>::new(engine());
    linker
        .root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let trace = accessor.with(|mut a| a.get().clone());
            trace.lock().unwrap().started.insert(ticket);
            Box::pin(async move {
                Err::<(bool,), _>(wasmtime::Error::msg(
                    "forbidden native async wait in zero-import Source profile",
                ))
            })
        })
        .unwrap();
    linker
        .root()
        .func_wrap(
            "gate",
            |mut ctx: StoreContextMut<'_, Arc<Mutex<RustGate>>>, (): ()| {
                ctx.gc(None)?;
                let mut s = ctx.data().lock().unwrap();
                wasmtime::ensure!(
                    s.started.is_empty()
                        && s.polled.is_empty()
                        && s.returned.is_empty()
                        && s.dropped.is_empty(),
                    "zero-import Source used native asynchronous I/O"
                );
                s.suspended_gc += 1;
                s.acknowledgments += 1;
                wasmtime::ensure!(s.acknowledgments <= 2, "duplicate zero-import GC gate");
                Ok((true,))
            },
        )
        .unwrap();
    linker
}
fn generated_fixtures() -> (Vec<u8>, Vec<u8>) {
    use sha2::{Digest, Sha256};
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let hashes = manifest["source_hashes"].as_object().unwrap();
    assert_eq!(hashes.len(), 9);
    for (name, expected) in hashes {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(fixture.join(name)).unwrap())
            ),
            expected.as_str().unwrap(),
            "unrecorded fixture source {name}"
        );
    }
    let mut components = vec![];
    for name in ["provider", "consumer"] {
        let bytes = std::fs::read(fixture.join(format!("{name}.wasm"))).unwrap();
        assert_eq!(
            bytes.len() as u64,
            manifest[name]["component_bytes"].as_u64().unwrap()
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            manifest[name]["component_sha256"].as_str().unwrap()
        );
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .unwrap();
        artifact(&format!("incoming-zero-rust-{name}"), &bytes);
        components.push(bytes);
    }
    let consumer = components.pop().unwrap();
    (components.pop().unwrap(), consumer)
}
#[test]
fn generated_rust_preserves_recursive_incoming_views_with_zero_async_imports() {
    let (provider, consumer) = generated_fixtures();
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_ASYNC_BORROWED_EXPORT_ZERO_RUST_SCOPES")
        .map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(
            &format!("incoming-zero-rust-source-observed-{observe}"),
            &source,
        );
        let drivers = if observe {
            super::super::driver_exports(&source)
        } else {
            vec![]
        };
        let bytes = generated_compose(&provider, &source, &consumer);
        artifact(
            &format!("incoming-zero-rust-composed-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(RustGate::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {
            ($value:expr) => {
                match $value {
                    Ok(v) => v,
                    Err(error) => {
                        drop(store);
                        eprintln!(
                            "incoming-zero-rust-failed-store-consumed native={:?}",
                            trace
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                        );
                        panic!("generated borrowed interop: {error:#}")
                    }
                }
            };
        }
        let instance = healthy!(drive(
            zero_linker().instantiate_async(&mut store, &component)
        ));
        let ci = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let ei = instance
            .get_export_index(&mut store, Some(&ci), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32, u32), ((u32, u32),)>(&mut store, ei)
            .unwrap();
        let si = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        for mode in 0..2 {
            for scope in 0..scopes {
                *trace.lock().unwrap() = RustGate {
                    first: if scope % 2 == 0 { 10 } else { 20 },
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let ((backings, operations),) =
                    healthy!(drive(exercise.call_async(&mut store, (scope, mode))));
                assert_eq!((backings, operations), (2, 2));
                healthy!(store.gc(None));
                {
                    let state = trace.lock().unwrap();
                    assert_eq!(state.acknowledgments, 2);
                    assert!(state.returned.is_empty());
                    assert!(state.dropped.is_empty());
                    assert!(state.started.is_empty() && state.polled.is_empty());
                    assert_eq!(state.pending_gc, 0);
                    assert_eq!(state.suspended_gc, 2);
                }
                if observe {
                    for (name, bound) in [
                        ("canonical-stats", 0),
                        ("async-ownership-stats", 0),
                        ("owned-result-stats", 2),
                    ] {
                        let i = instance
                            .get_export_index(&mut store, Some(&si), name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, i)
                            .unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= bound);
                    }
                    for name in &drivers {
                        let i = instance
                            .get_export_index(&mut store, Some(&si), name)
                            .unwrap();
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, i)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                if scope < 4 || (scope + 1) % 1000 == 0 {
                    println!(
                        "incoming-zero-rust observed={observe} mode={mode} scope={scope} physical-backing=2 source-completions=2 native-io=0 pending-sibling-isolated=true caller-owns=true incoming-borrow-forwarded=true expired-view-rejected=true normal-typed-caught-Source-errors=true live=0"
                    );
                }
            }
            println!(
                "incoming-zero-rust observed={observe} mode={mode} scopes={scopes} scope-pairs={scopes} recursive-shapes=4 inner-shapes=4 async-imports=0 same-and-distinct=true physical-backing-drops={} source-completions={} native-io=0 callback-entry-GC=0 checked-post-Pending-gate-GC={} checked-return-GC={scopes} both-generated-Rust-components=true owner-only-waiter-API-rejected=true both-directions=true healthy-roots-empty=true drivers={} live=0",
                2 * scopes,
                2 * scopes,
                2 * scopes,
                drivers.len()
            );
        }
    }
}
