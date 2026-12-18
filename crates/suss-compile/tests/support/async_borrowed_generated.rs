//! Independent generated Rust caller -> Suss -> borrowed Rust resource method.
use super::*;
const PROVIDER: &str = "test:async-borrowed/storage@1.0.0";
const FIXTURE: &str = "../../tests/fixtures/wit-async-borrowed-rust";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [receiver-value donor-value ticket label fail source-error]
 (future
  (let [receiver (host/open receiver-value) donor (host/open donor-value)
        id (host/identity donor) request (host/read-owned receiver donor ticket label fail)]
   (try
    (when-not (rejected (fn [] (host/read donor))) (throw "donor alias did not move"))
    (when-not (rejected (fn [] (suss.resource/close! receiver))) (throw "receiver loan did not protect close"))
    (let [reply (await request)]
     (when-not (== (host/read receiver) receiver-value) (throw "borrowed receiver changed"))
     (if (suss.result/err? reply) reply
      (let [returned (suss.result/value reply)]
       (when-not (and (== (host/read returned) donor-value) (== (host/identity returned) id)
                     (rejected (fn [] (host/read donor))))
        (throw "returned donor identity changed"))
       (if source-error (do (suss.resource/close! returned) (throw [:source ticket])) reply))))
    (catch :default error
     (if (= error [:source ticket]) (suss.result/err (str "caught-source-" ticket)) (throw error)))
    (finally
     (await (suss.resource/await-borrows receiver))
     (suss.resource/close! receiver))))))"#;
// The scope must drain the receiver loan without awaiting the import in
// the body. The result lease stays unclaimed until after scope restoration.
const SCOPED: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [receiver-value donor-value ticket label fail source-error]
  (future
    (let [pending
          (call-with-task-scope
            (fn []
              (let [receiver (host/open receiver-value)
                    donor (host/open donor-value)
                    id (host/identity donor)
                    request (host/read-owned receiver donor ticket label fail)]
                (when-not (and (rejected (fn [] (host/read donor)))
                               (rejected (fn [] (suss.resource/close! receiver)))
                               (== receiver-value (host/read receiver)))
                  (throw "loan or transfer failed"))
                [request receiver id])))
          _ (when-not (rejected (fn [] (host/read (nth pending 1))))
              (throw "receiver escaped scope"))
          reply (await (nth pending 0))]
      (if (suss.result/err? reply) reply
        (let [returned (suss.result/value reply)]
          (when-not (and (== (host/read returned) donor-value)
                         (== (host/identity returned) (nth pending 2)))
            (throw "physical owner changed"))
          (if source-error
            (try (suss.resource/close! returned) (throw [:source ticket])
                 (catch :default error
                   (if (= error [:source ticket]) (suss.result/err (str "caught-source-" ticket)) (throw error))))
            reply))))))"#;

fn compile(program: &str, label: &str) -> Vec<u8> {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let api = std::fs::read_to_string(fixture.join("api.wit")).unwrap();
    let schema = api[..api.find(" record counters").unwrap()].to_owned()
        + "}\nworld api {import storage; use storage.{counter}; export run:async func(receiver:u64,donor:u64,ticket:u32,label:string,fail:bool,source-error:bool)->result<own<counter>,string>;}";
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, program).unwrap();
    task_scopes::save_inputs(label, program, &schema);
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{PROVIDER}#[method]counter.read-owned"),
            source: Symbol::namespaced("host", "read-owned"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &schema).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual = vec![];
    let mut methods = 0;
    for (key, item) in &resolve.worlds[world].imports {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for (name, f) in &resolve.interfaces[*id].functions {
                actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                if let wit_parser::FunctionKind::AsyncMethod(resource) = f.kind {
                    let wit_parser::Type::Id(receiver) = f.params[0].ty else {
                        panic!("missing implicit receiver")
                    };
                    assert!(
                        matches!(resolve.types[receiver].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(id)) if id==resource)
                    );
                    methods += 1;
                }
            }
        }
    }
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    actual.sort();
    mapped.sort();
    assert_eq!(actual, mapped);
    assert_eq!(methods, 1);
    println!(
        "public-file-aot borrowed-generated upstream-AsyncMethod=1 complete-paths={actual:?} compiler-source-sha256={}",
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
    aliases.alias(Alias::InstanceExport {
        instance: 2,
        kind: ComponentExportKind::Func,
        name: "run",
    });
    // wit-bindgen preserves the world-level `use storage.{counter}` as a root
    // named type import. Supply that exact alias from the shared provider.
    aliases.alias(Alias::InstanceExport {
        instance: 1,
        kind: ComponentExportKind::Type,
        name: "counter",
    });
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        2,
        [
            (PROVIDER, ComponentExportKind::Instance, 1),
            ("counter", ComponentExportKind::Type, 2),
            ("run", ComponentExportKind::Func, 2),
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
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(nested, vec![provider, source, consumer]);
    bytes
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
        artifact(&format!("borrowed-generated-{name}"), &bytes);
        components.push(bytes);
    }
    let consumer = components.pop().unwrap();
    (components.pop().unwrap(), consumer)
}
#[derive(Debug, Default)]
struct RustGate {
    first: u32,
    pending_gc: u32,
    suspended_gc: u32,
    started: BTreeSet<u32>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    dropped: Vec<u32>,
    acknowledgments: u32,
    wakers: Vec<Waker>,
}
struct RustIo {
    ticket: u32,
    trace: Arc<Mutex<RustGate>>,
}
impl Drop for RustIo {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .dropped
            .push(self.ticket);
    }
}
fn generated_linker() -> Linker<Arc<Mutex<RustGate>>> {
    let mut linker = Linker::<Arc<Mutex<RustGate>>>::new(engine());
    linker
        .root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut access| {
                let mut ctx = access.as_context_mut();
                (ctx.data().clone(), ctx.gc(None))
            });
            assert!(trace.lock().unwrap().started.insert(ticket));
            let operation = RustIo {
                ticket,
                trace: trace.clone(),
            };
            Box::pin(async move {
                gc?;
                trace.lock().unwrap().pending_gc += 1;
                std::future::poll_fn(|cx| {
                    let mut s = trace.lock().unwrap();
                    s.polled.insert(ticket);
                    if s.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                trace.lock().unwrap().returned.push(ticket);
                drop(operation);
                Ok((true,))
            })
        })
        .unwrap();
    linker
        .root()
        .func_wrap(
            "gate",
            |mut ctx: StoreContextMut<'_, Arc<Mutex<RustGate>>>, (): ()| {
                let trace = ctx.data().clone();
                {
                    let s = trace.lock().unwrap();
                    if s.acknowledgments == 0 && s.polled.len() != 2 {
                        return Ok((false,));
                    }
                }
                // Both operations have actually polled Pending at the first gate;
                // the unrelated sibling is still Pending at the second gate.
                ctx.gc(None)?;
                let mut s = trace.lock().unwrap();
                s.suspended_gc += 1;
                if s.acknowledgments == 0 {
                    if s.polled.len() != 2 {
                        return Ok((false,));
                    }
                    assert!(s.returned.is_empty() && s.dropped.is_empty());
                    let first = s.first;
                    s.released.insert(first);
                } else {
                    assert_eq!(s.acknowledgments, 1);
                    assert_eq!(s.returned, vec![s.first]);
                    assert_eq!(s.dropped, vec![s.first]);
                    let last = 30 - s.first;
                    s.released.insert(last);
                }
                s.acknowledgments += 1;
                for w in s.wakers.drain(..) {
                    w.wake();
                }
                Ok((true,))
            },
        )
        .unwrap();
    linker
}
fn driver_exports(bytes: &[u8]) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ComponentSection { .. }
            | wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(section) if depth == 0 => {
                for export in section {
                    let export = export.unwrap();
                    if export.name.name.starts_with("async-retirement-stats") {
                        names.push(export.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert!(!names.is_empty());
    names
}
#[test]
fn generated_rust_caller_and_borrowed_provider_preserve_owners_through_suss() {
    exercise(
        SOURCE,
        "borrowed-generated",
        "SUSS_ASYNC_BORROWED_RUST_SCOPES",
    )
}

#[test]
fn task_scope_drains_generated_rust_loan_before_late_result_claim() {
    exercise(SCOPED, "task-scope-generated", "SUSS_TASK_SCOPE_SCOPES")
}

fn exercise(program: &str, profile: &str, scope_variable: &str) {
    let (provider, consumer) = generated_fixtures();
    let original = compile(program, profile);
    let observed = async_owned_result_stats::with_scopes(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var(scope_variable).map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, source) in [(false, original), (true, observed)] {
        artifact(&format!("{profile}-source-observed-{observe}"), &source);
        let drivers = if observe {
            driver_exports(&source)
        } else {
            vec![]
        };
        let bytes = generated_compose(&provider, &source, &consumer);
        artifact(&format!("{profile}-composed-observed-{observe}"), &bytes);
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
                            "borrowed-generated-failed-store-consumed native={:?}",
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
            generated_linker().instantiate_async(&mut store, &component)
        ));
        let ci = instance
            .get_export_index(&mut store, None, "consumer-view")
            .unwrap();
        let ei = instance
            .get_export_index(&mut store, Some(&ci), "exercise")
            .unwrap();
        let exercise = instance
            .get_typed_func::<(u32,), ((u32, u32),)>(&mut store, ei)
            .unwrap();
        let si = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        for scope in 0..scopes {
            *trace.lock().unwrap() = RustGate {
                first: if scope % 2 == 0 { 10 } else { 20 },
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            let ((backings, operations),) =
                healthy!(drive(exercise.call_async(&mut store, (scope,))));
            assert_eq!((backings, operations), (4, 2));
            healthy!(store.gc(None));
            {
                let state = trace.lock().unwrap();
                assert_eq!(state.acknowledgments, 2);
                assert_eq!(state.returned, vec![state.first, 30 - state.first]);
                assert_eq!(state.dropped, state.returned);
                assert_eq!(state.started.len(), 2);
                assert_eq!(state.pending_gc, 2);
                assert_eq!(state.suspended_gc, 2);
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                    ("task-scope-stats", 0),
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
                    "{profile} observed={observe} scope={scope} physical-backing=4 native-io=2 pending-sibling-isolated=true receiver-borrow=true donor-own-return=true normal-typed-caught-Source-errors=true live=0"
                );
            }
        }
        println!(
            "{profile} observed={observe} scopes={scopes} scope-pairs={scopes} physical-backing-drops={} native-io={} checked-Pending-GC={} checked-return-GC={scopes} both-generated-Rust-components=true both-directions=true healthy-roots-empty=true drivers={} live=0",
            4 * scopes,
            2 * scopes,
            2 * scopes,
            drivers.len()
        );
    }
}
