//! Source-defined resource argument guards with an actual Suss provider/consumer.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
use std::collections::BTreeMap;
use wasmtime::component::{ComponentExportIndex, Instance};
#[path = "async_allocation_attempts.rs"]
mod attempts;
const MAIN: &str = "test:local-arguments/storage@1.0.0";
const CASES: u32 = 18;
const API: &str = r#"package test:local-arguments@1.0.0;
interface storage {
 resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;}
 record view {owner:borrow<counter>,wide:u64,label:string}
 mixed:async func(taken:option<own<counter>>,views:list<view>,ticket:u32)->tuple<u64,string>;
 retained:func(ticket:u32)->result<u64,string>;
}
interface other {resource counter {constructor(value:u64);read:func()->u64;}}
world provider {
 import opened:func(id:u32,value:u64,kind:u32);
 import dropped:func(id:u32,value:u64,kind:u32);
 import read-probe:func(id:u32,value:u64,kind:u32);
 import entered:func(ticket:u32,value:u64,label:string);
 import wait:async func(ticket:u32)->bool;
 export storage;export foreign:other;
}
world consumer {
 import guarded:func(row:u32,steps:u32);
 import storage;import foreign:other;use storage.{counter};
 export remember:async func(owner:borrow<counter>)->u64;
 export run:async func(owner:borrow<counter>,value:u64,label:string,row:u32,invalid:bool)->tuple<u64,string>;
 export hold:async func(owner:borrow<counter>,value:u64,label:string)->tuple<u64,string>;
 export retained:func(ticket:u32)->result<u64,string>;
}"#;
const PROVIDER: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def next-id (atom 0)) (def held (atom {}))
(defn destroy [state] (host/dropped (:id state) (:value state) (:kind state)))
(defn create [context value kind]
 (let [id (swap! next-id inc)] (host/opened id value kind)
  (suss.resource/create context {:id id :value value :kind kind} destroy)))
(defn make [value] (create "test:local-arguments/storage@1.0.0#counter" value 0))
(defn foreign-make [value] (create "foreign#counter" value 1))
(defn read [owner]
 (let [state (suss.resource/state owner)] (host/read-probe (:id state) (:value state) (:kind state)) (:value state)))
(defn identity [owner] (:id (suss.resource/state owner)))
(defn retained [ticket] (try [:ok (read (get @held ticket))] (catch :default error [:err "expired"])))
(defn mixed [taken views ticket]
 (future
  (let [owners (mapv :owner views) states (mapv suss.resource/state owners)
        value (:wide (nth views 0)) label (:label (nth views 0))
        donor (if (= (nth taken 0) :some) (nth taken 1) nil)
        donor-state (if (nil? donor) nil (suss.resource/state donor))]
   (when-not (and (== (count views) 2) (every? (fn [view] (and (== (:wide view) value) (= (:label view) label))) views)
                  (every? (fn [state] (and (== (:value state) value) (== (:kind state) 0))) states))
    (throw "Source provider decoded wrong nested values or context"))
   (swap! held assoc ticket (nth owners 0))
   (host/entered ticket value label)
   (try
    (await (host/wait ticket))
    (doseq [i (range (count owners))]
     (when-not (identical? (nth states i) (suss.resource/state (nth owners i))) (throw "Source borrowed map identity changed")))
    [value label]
    (finally
     (when-not (nil? donor)
      (when-not (and (identical? donor-state (suss.resource/state donor)) (== (:value donor-state) value) (== (:kind donor-state) 0))
       (throw "Source owned map identity changed"))
      (suss.resource/close! donor)))))))"#;
const CONSUMER: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def stale (atom nil)) (def held (atom {}))
(defn retained [ticket] (try [:ok (host/read (get @held ticket))] (catch :default error [:err "expired"])))
(defn hold [owner value label]
 (future (swap! held assoc 30 owner)
  (let [reply (await (host/mixed [:none] [{:owner owner :wide value :label label} {:owner owner :wide value :label label}] 30))]
   (when-not (= reply [value label]) (throw "sibling exact result changed")) reply)))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn remember [owner] (future (reset! stale owner) (host/read owner)))
(defn reject-arguments [owner donor closed foreign moved value label row views view]
     (let [effects (atom [])
           bad-owner (case row 0 7 5 closed 12 @stale 13 {:resource owner} 14 moved 15 [:resource owner] 16 foreign owner)
           bad-view (case row 1 (dissoc view :owner) 2 (assoc view :label 7) 3 (assoc view :wide -1) (assoc view :owner bad-owner))
           bad-views (case row 4 "not-a-list" 8 [view (assoc view :owner closed)] [bad-view bad-view])
           taken (case row 7 [:some owner] 9 [:some 123] 10 [:unknown] 17 [:some foreign] [:some donor])]
      (when-not (rejected (fn []
       (host/mixed
        (do (swap! effects conj :taken) taken)
        (do (swap! effects conj :views) (if (== row 11) (throw :argument) bad-views))
        (do (swap! effects conj :ticket) (if (== row 6) -1 900)))))
       (throw "invalid incoming view reached Source provider"))
      (when-not (= @effects (if (== row 11) [:taken :views] [:taken :views :ticket]))
       (throw "incoming argument evaluation order changed"))
      (host/guarded row (reduce (fn [code step] (+ (* code 4) (case step :taken 1 :views 2 :ticket 3))) 0 @effects))))
(defn run [owner value label row invalid]
 (future
  (swap! held assoc 10 owner)
  (let [moved (host/open value) donor (host/open value) closed (host/open value)
        foreign (host/foreign-open value) view {:owner owner :wide value :label label} views [view view]]
   (suss.resource/close! closed)
   (try
    (let [warm (await (host/mixed [:some moved] views 20))]
     (when-not (= warm [value label]) (throw "warmup changed payload")))
    (when-not (rejected (fn [] (host/read moved))) (throw "warmup donor did not move"))
    (when-not (rejected (fn [] (host/read @stale))) (throw "previous async scope did not expire"))
    (if invalid (reject-arguments owner donor closed foreign moved value label row views view) (host/guarded row 0))
    (when-not (and (== (host/read owner) value) (== (host/read donor) value) (== (host/foreign-read foreign) value))
     (throw "invalid incoming argument changed ownership"))
    (let [request (host/mixed [:some donor] views 10)]
     (when-not (rejected (fn [] (host/read donor))) (throw "valid donor did not move"))
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "incoming view acquired close authority"))
     (when-not (rejected (fn [] (suss.resource/await-borrows owner))) (throw "incoming view acquired owned waiter authority"))
     (let [reply (await request)]
      (when-not (and (= reply [value label]) (== (host/read owner) value)) (throw "incoming exact result changed"))
      reply))
    (finally (suss.resource/close! foreign))))))"#;
fn selected_functions(
    resolve: &wit_parser::Resolve,
    world: wit_parser::WorldId,
    imports: bool,
) -> Vec<String> {
    let mut out = vec![];
    let items = if imports {
        &resolve.worlds[world].imports
    } else {
        &resolve.worlds[world].exports
    };
    for (key, item) in items {
        let name = resolve.name_world_key(key);
        match item {
            wit_parser::WorldItem::Function(_) => out.push(name),
            wit_parser::WorldItem::Interface { id, .. } => {
                for f in resolve.interfaces[*id].functions.keys() {
                    out.push(format!("{name}#{f}"));
                }
            }
            wit_parser::WorldItem::Type { .. } => (),
        }
    }
    out.sort();
    out
}
fn compile_component(provider: bool) -> Vec<u8> {
    let (program, world_name) = if provider {
        (PROVIDER, "provider")
    } else {
        (CONSUMER, "consumer")
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let path = dir.path().join("api.wit");
    std::fs::write(&source, program).unwrap();
    std::fs::write(&path, API).unwrap();
    let mut options = AotOptions::default();
    if provider {
        options.imports = ["opened", "dropped", "read-probe", "entered"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("host", n)))
            .collect();
        options.async_imports = vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }];
        options.exports = [
            (format!("{MAIN}#[constructor]counter"), "make"),
            (format!("{MAIN}#[method]counter.read"), "read"),
            (format!("{MAIN}#[method]counter.identity"), "identity"),
            (format!("{MAIN}#mixed"), "mixed"),
            (format!("{MAIN}#retained"), "retained"),
            ("foreign#[constructor]counter".into(), "foreign-make"),
            ("foreign#[method]counter.read".into(), "read"),
        ]
        .into_iter()
        .map(|(p, n)| (p, Symbol::namespaced("app", n)))
        .collect();
    } else {
        options.imports = [
            (format!("{MAIN}#[constructor]counter"), "open"),
            (format!("{MAIN}#[method]counter.read"), "read"),
            (format!("{MAIN}#[method]counter.identity"), "identity"),
            (format!("{MAIN}#retained"), "remote-retained"),
            ("foreign#[constructor]counter".into(), "foreign-open"),
            ("foreign#[method]counter.read".into(), "foreign-read"),
        ]
        .into_iter()
        .map(|(p, n)| (p, Symbol::namespaced("host", n)))
        .collect();
        options
            .imports
            .push(("guarded".into(), Symbol::namespaced("host", "guarded")));
        options.async_imports = vec![AsyncImportMapping {
            wit_name: format!("{MAIN}#mixed"),
            source: Symbol::namespaced("host", "mixed"),
        }];
        options.exports = ["remember", "run", "hold", "retained"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect();
    }
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", API).unwrap();
    let world = resolve.select_world(&[package], Some(world_name)).unwrap();
    let actual_imports = selected_functions(&resolve, world, true);
    let actual_exports = selected_functions(&resolve, world, false);
    let mut imports = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    let mut exports = options
        .exports
        .iter()
        .map(|m| m.0.clone())
        .collect::<Vec<_>>();
    imports.sort();
    exports.sort();
    assert_eq!(actual_imports, imports);
    assert_eq!(actual_exports, exports);
    let items = if provider {
        &resolve.worlds[world].exports
    } else {
        &resolve.worlds[world].imports
    };
    let mut resource_ids = vec![];
    let mut async_count = 0;
    for item in items.values() {
        if let wit_parser::WorldItem::Interface { id, .. } = item {
            for t in resolve.interfaces[*id].types.values() {
                if matches!(resolve.types[*t].kind, wit_parser::TypeDefKind::Resource) {
                    assert_eq!(
                        resolve.types[*t].owner,
                        wit_parser::TypeOwner::Interface(*id)
                    );
                    resource_ids.push(*t);
                }
            }
            for f in resolve.interfaces[*id].functions.values() {
                if f.kind.is_async() {
                    assert_eq!(f.kind, wit_parser::FunctionKind::AsyncFreestanding);
                    assert_eq!(f.name, "mixed");
                    let mut live = wit_parser::LiveTypes::default();
                    for p in &f.params {
                        live.add_type(&resolve, &p.ty);
                    }
                    let (own, borrow) =
                        live.iter()
                            .fold((0, 0), |(a, b), t| match resolve.types[t].kind {
                                wit_parser::TypeDefKind::Handle(wit_parser::Handle::Own(_)) => {
                                    (a + 1, b)
                                }
                                wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_)) => {
                                    (a, b + 1)
                                }
                                _ => (a, b),
                            });
                    assert!(own >= 1 && borrow >= 1);
                    async_count += 1;
                }
            }
        }
    }
    assert_eq!(resource_ids.len(), 2);
    assert_ne!(resource_ids[0], resource_ids[1]);
    assert_eq!(async_count, 1);
    if !provider {
        let mut incoming = 0;
        for item in resolve.worlds[world].exports.values() {
            if let wit_parser::WorldItem::Function(f) = item {
                if f.kind.is_async() {
                    assert_eq!(f.kind, wit_parser::FunctionKind::AsyncFreestanding);
                    assert!(
                        matches!(f.params[0].ty,wit_parser::Type::Id(t)if matches!(resolve.types[t].kind,wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))))
                    );
                    incoming += 1;
                }
            }
        }
        assert_eq!(incoming, 3);
    }
    println!(
        "public-file-aot local-arguments role={world_name} complete-imports={} complete-exports={} resource-contexts=2 upstream-nested-own-borrow=true compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        imports.len(),
        exports.len(),
        suss_compile::compiler_source_sha256(),
        Sha256::digest(program),
        Sha256::digest(API)
    );
    let bytes = compile_file_with_options(&source, &path, Some(world_name), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
fn compose(provider: &[u8], consumer: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut outer = wasm_encoder::Component::new();
    let mut types = ComponentTypeSection::new();
    types
        .function()
        .params([
            ("id", PrimitiveValType::U32),
            ("value", PrimitiveValType::U64),
            ("kind", PrimitiveValType::U32),
        ])
        .result(None);
    types
        .function()
        .params([
            ("ticket", PrimitiveValType::U32),
            ("value", PrimitiveValType::U64),
            ("label", PrimitiveValType::String),
        ])
        .result(None);
    types
        .function()
        .async_(true)
        .params([("ticket", PrimitiveValType::U32)])
        .result(Some(PrimitiveValType::Bool.into()));
    types
        .function()
        .params([
            ("row", PrimitiveValType::U32),
            ("steps", PrimitiveValType::U32),
        ])
        .result(None);
    outer.section(&types);
    let mut imports = ComponentImportSection::new();
    for n in ["opened", "dropped", "read-probe"] {
        imports.import(n, ComponentTypeRef::Func(0));
    }
    imports.import("entered", ComponentTypeRef::Func(1));
    imports.import("wait", ComponentTypeRef::Func(2));
    imports.import("guarded", ComponentTypeRef::Func(3));
    outer.section(&imports);
    for bytes in [provider, consumer] {
        outer.section(&RawSection {
            id: ComponentSectionId::Component.into(),
            data: bytes,
        });
    }
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        0,
        [
            ("opened", ComponentExportKind::Func, 0),
            ("dropped", ComponentExportKind::Func, 1),
            ("read-probe", ComponentExportKind::Func, 2),
            ("entered", ComponentExportKind::Func, 3),
            ("wait", ComponentExportKind::Func, 4),
        ],
    );
    outer.section(&instances);
    let mut aliases = ComponentAliasSection::new();
    for name in [MAIN, "foreign"] {
        aliases.alias(Alias::InstanceExport {
            instance: 0,
            kind: ComponentExportKind::Instance,
            name,
        });
    }
    outer.section(&aliases);
    let mut instances = ComponentInstanceSection::new();
    instances.instantiate(
        1,
        [
            (MAIN, ComponentExportKind::Instance, 1),
            ("foreign", ComponentExportKind::Instance, 2),
            ("guarded", ComponentExportKind::Func, 5),
        ],
    );
    outer.section(&instances);
    let mut exports = ComponentExportSection::new();
    exports.export("provider-view", ComponentExportKind::Instance, 0, None);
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
    assert_eq!(nested, [provider, consumer]);
    println!(
        "local-arguments-composition exact-Source-provider=true exact-Source-consumer=true components=2 Rust-resource-provider=false"
    );
    bytes
}
#[derive(Default, Debug)]
struct Events {
    opened: Vec<(u32, u64, u32)>,
    live: BTreeMap<u32, (u64, u32)>,
    dropped: Vec<(u32, u64, u32)>,
    reads: Vec<(u32, u64, u32)>,
    entered: Vec<(u32, u64, String)>,
    guarded: Vec<(u32, u32)>,
    expected_invalid: bool,
    expected_row: u32,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    io_drops: Vec<u32>,
    wakers: Vec<Waker>,
}
type SharedEvents = Arc<Mutex<Events>>;
struct NativeIo {
    trace: SharedEvents,
    ticket: u32,
}
impl Drop for NativeIo {
    fn drop(&mut self) {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .io_drops
            .push(self.ticket);
    }
}
fn native_linker() -> Linker<SharedEvents> {
    let mut l = Linker::<SharedEvents>::new(engine());
    l.root()
        .func_wrap(
            "guarded",
            |cx: StoreContextMut<'_, SharedEvents>, (row, steps): (u32, u32)| {
                let mut t = cx.data().lock().unwrap();
                wasmtime::ensure!(
                    row == t.expected_row
                        && row < CASES
                        && steps
                            == if t.expected_invalid {
                                if row == 11 { 6 } else { 27 }
                            } else {
                                0
                            },
                    "invalid-argument evaluation order changed"
                );
                wasmtime::ensure!(
                    t.entered.iter().map(|v| v.0).collect::<Vec<_>>() == [30, 20]
                        && t.guarded.is_empty()
                        && t.live.len() == 4,
                    "rejection witness duplicated, reached provider or changed resource ownership"
                );
                t.guarded.push((row, steps));
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "opened",
            |mut cx: StoreContextMut<'_, SharedEvents>, (id, value, kind): (u32, u64, u32)| {
                let mut t = cx.data().lock().unwrap();
                wasmtime::ensure!(
                    t.live.insert(id, (value, kind)).is_none(),
                    "Source duplicate identity"
                );
                t.opened.push((id, value, kind));
                drop(t);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "dropped",
            |mut cx: StoreContextMut<'_, SharedEvents>, (id, value, kind): (u32, u64, u32)| {
                let mut t = cx.data().lock().unwrap();
                wasmtime::ensure!(
                    t.live.remove(&id) == Some((value, kind)),
                    "Source destructor wrong id/value/context or duplicate"
                );
                t.dropped.push((id, value, kind));
                drop(t);
                cx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "read-probe",
            |cx: StoreContextMut<'_, SharedEvents>, (id, value, kind): (u32, u64, u32)| {
                let mut t = cx.data().lock().unwrap();
                wasmtime::ensure!(
                    t.live.get(&id) == Some(&(value, kind)),
                    "Source read-probe refers to destroyed/wrong-context backing"
                );
                t.reads.push((id, value, kind));
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap(
            "entered",
            |cx: StoreContextMut<'_, SharedEvents>, (ticket, value, label): (u32, u64, String)| {
                cx.data()
                    .lock()
                    .unwrap()
                    .entered
                    .push((ticket, value, label));
                Ok(())
            },
        )
        .unwrap();
    l.root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let trace = accessor.with(|mut a| a.get().clone());
            Box::pin(async move {
                let io = NativeIo {
                    trace: trace.clone(),
                    ticket,
                };
                std::future::poll_fn(|cx| {
                    let mut t = trace.lock().unwrap();
                    t.polled.insert(ticket);
                    if t.released.contains(&ticket) {
                        Poll::Ready(())
                    } else {
                        t.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                trace.lock().unwrap().returned.push(ticket);
                drop(io);
                Ok((true,))
            })
        })
        .unwrap();
    l
}
fn index(
    instance: Instance,
    store: &mut Store<SharedEvents>,
    path: &[&str],
) -> ComponentExportIndex {
    let mut parent = None;
    for name in path {
        parent = Some(
            instance
                .get_export_index(&mut *store, parent.as_ref(), name)
                .unwrap(),
        );
    }
    parent.unwrap()
}
fn driver_names(bytes: &[u8], expected: usize) -> Vec<String> {
    let (mut depth, mut names) = (0, vec![]);
    for p in wasmparser::Parser::new(0).parse_all(bytes) {
        match p.unwrap() {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            wasmparser::Payload::ComponentExportSection(exports) if depth == 0 => {
                for e in exports {
                    let e = e.unwrap();
                    if e.name.name.starts_with("async-retirement-stats") {
                        names.push(e.name.name.to_owned());
                    }
                }
            }
            _ => (),
        }
    }
    assert_eq!(names.len(), expected);
    names
}
fn release_event(trace: &SharedEvents, ticket: u32) {
    let mut t = trace.lock().unwrap();
    t.released.insert(ticket);
    for w in t.wakers.drain(..) {
        w.wake();
    }
}
#[test]
fn source_local_resources_reject_invalid_arguments_before_allocations_or_ownership_changes() {
    let provider = compile_component(true);
    let consumer = compile_component(false);
    let provider_observed =
        local_resource_stats::instrument(&async_owned_result_stats::instrument(
            &async_ownership_stats::instrument(&canonical_stats::instrument(&provider)),
        ));
    let consumer_observed = async_owned_result_stats::instrument(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&consumer)),
    );
    assert!(provider_observed.starts_with(&provider) && consumer_observed.starts_with(&consumer));
    for (observe, provider, consumer) in [
        (false, provider, consumer),
        (true, provider_observed, consumer_observed),
    ] {
        artifact(
            &format!("local-arguments-provider-observed-{observe}-production"),
            &provider,
        );
        artifact(
            &format!("local-arguments-consumer-observed-{observe}-production"),
            &consumer,
        );
        let executed = attempts::instrument_canonical_allocator(&attempts::instrument_import(
            &consumer,
            0,
            "local-argument-frame-attempts",
        ));
        artifact(
            &format!("local-arguments-consumer-observed-{observe}-executed"),
            &executed,
        );
        let bytes = compose(&provider, &executed);
        artifact(
            &format!("local-arguments-observed-{observe}-composed"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(engine())
                .map(|(n, _)| n)
                .collect::<BTreeSet<_>>(),
            [
                "opened",
                "dropped",
                "read-probe",
                "entered",
                "wait",
                "guarded"
            ]
            .into_iter()
            .collect()
        );
        let trace = Arc::new(Mutex::new(Events::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(250_000_000).unwrap();
        macro_rules! healthy{($v:expr)=>{match $v{Ok(v)=>v,Err(error)=>{drop(store);let t=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);eprintln!("failed-local-arguments-Store-consumed opened={:?} Source-dropped={:?} reads={:?} entered={:?} polled={:?} returned={:?} IO={:?} live={:?}",t.opened,t.dropped,t.reads,t.entered,t.polled,t.returned,t.io_drops,t.live);panic!("local argument matrix failed after whole Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(
            native_linker().instantiate_async(&mut store, &component)
        ));
        let make_i = index(
            instance,
            &mut store,
            &["provider-view", MAIN, "[constructor]counter"],
        );
        let read_i = index(
            instance,
            &mut store,
            &["provider-view", MAIN, "[method]counter.read"],
        );
        let id_i = index(
            instance,
            &mut store,
            &["provider-view", MAIN, "[method]counter.identity"],
        );
        let p_retained_i = index(instance, &mut store, &["provider-view", MAIN, "retained"]);
        let make = healthy!(instance.get_typed_func::<(u64,), (ResourceAny,)>(&mut store, make_i));
        let read = healthy!(instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, read_i));
        let identity =
            healthy!(instance.get_typed_func::<(ResourceAny,), (u32,)>(&mut store, id_i));
        let provider_retained = healthy!(
            instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, p_retained_i)
        );
        let run_i = index(instance, &mut store, &["consumer-view", "run"]);
        let hold_i = index(instance, &mut store, &["consumer-view", "hold"]);
        let remember_i = index(instance, &mut store, &["consumer-view", "remember"]);
        let retained_i = index(instance, &mut store, &["consumer-view", "retained"]);
        let run = healthy!(
            instance.get_typed_func::<(ResourceAny, u64, String, u32, bool), ((u64, String),)>(
                &mut store, run_i
            )
        );
        let hold = healthy!(
            instance
                .get_typed_func::<(ResourceAny, u64, String), ((u64, String),)>(&mut store, hold_i)
        );
        let remember =
            healthy!(instance.get_typed_func::<(ResourceAny,), (u64,)>(&mut store, remember_i));
        let retained = healthy!(
            instance.get_typed_func::<(u32,), (Result<u64, String>,)>(&mut store, retained_i)
        );
        let mut counters = Vec::new();
        for name in [
            "canonical-allocation-attempts",
            "local-argument-frame-attempts",
        ] {
            let i = index(instance, &mut store, &["consumer-view", name]);
            counters.push(healthy!(
                instance.get_typed_func::<(), (u64,)>(&mut store, i)
            ));
        }
        let mut consumer_stats = vec![];
        let mut provider_stats = vec![];
        let mut drivers = vec![];
        if observe {
            for n in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
            ] {
                let i = index(instance, &mut store, &["consumer-view", n]);
                consumer_stats.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, i)
                ));
            }
            for n in [
                "canonical-stats",
                "async-ownership-stats",
                "owned-result-stats",
                "resource-stats",
            ] {
                let i = index(instance, &mut store, &["provider-view", n]);
                provider_stats.push(healthy!(
                    instance.get_typed_func::<(), (u64,)>(&mut store, i)
                ));
            }
            for (role, names) in [
                ("provider-view", driver_names(&provider, 1)),
                ("consumer-view", driver_names(&consumer, 3)),
            ] {
                for n in names {
                    let i = index(instance, &mut store, &[role, &n]);
                    drivers.push(healthy!(
                        instance.get_typed_func::<(), (u32,)>(&mut store, i)
                    ));
                }
            }
        }
        for row in 0..CASES {
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][row as usize % 5];
            let sibling_value = (1u64 << 63) + 31 + (row % 3) as u64;
            let label = format!("local-guard-{} λ\u{0}🦀", row % 7);
            let sibling_label = format!("sibling:{label}");
            let mut control_delta = None;
            for invalid in [false, true] {
                {
                    let mut t = trace.lock().unwrap();
                    assert!(t.live.is_empty());
                    *t = Events {
                        expected_invalid: invalid,
                        expected_row: row,
                        ..Default::default()
                    };
                }
                store.set_fuel(250_000_000).unwrap();
                let a = healthy!(drive(make.call_async(&mut store, (value,)))).0;
                let b = healthy!(drive(make.call_async(&mut store, (sibling_value,)))).0;
                assert!(a.owned() && b.owned());
                assert_eq!(a.ty(), b.ty());
                let first = trace.lock().unwrap().opened[0].0;
                assert_eq!(
                    healthy!(drive(identity.call_async(&mut store, (a,)))).0,
                    first
                );
                assert_eq!(
                    healthy!(drive(identity.call_async(&mut store, (b,)))).0,
                    first + 1
                );
                assert_eq!(
                    healthy!(drive(remember.call_async(&mut store, (a,)))).0,
                    value
                );
                let result=drive(store.run_concurrent(async|accessor|{
     let mut sibling=pin!(hold.call_concurrent(accessor,(b,sibling_value,sibling_label.clone())));
     let mut ready=false;for _ in 0..128{std::future::poll_fn(|cx|{pending(sibling.as_mut(),cx)?;Poll::Ready(Ok::<_,wasmtime::Error>(()))}).await?;yield_to_store().await;if trace.lock().unwrap().polled.contains(&30){ready=true;break;}}
     wasmtime::ensure!(ready,"actual Source-defined sibling did not reach Pending I/O");
     wasmtime::ensure!(retained.call_concurrent(accessor,(30,)).await?.0==Ok(sibling_value)&&provider_retained.call_concurrent(accessor,(30,)).await?.0==Ok(sibling_value),"both sibling call scopes must be active");
     let mut before=[0;2];for(i,c)in counters.iter().enumerate(){before[i]=c.call_concurrent(accessor,()).await?.0;}
     let canonical_before=if observe{Some((consumer_stats[0].call_concurrent(accessor,()).await?.0,provider_stats[0].call_concurrent(accessor,()).await?.0))}else{None};
     let mut target=pin!(run.call_concurrent(accessor,(a,value,label.clone(),row,invalid)));
     let mut entered=false;for _ in 0..512{
      std::future::poll_fn(|cx|{pending(target.as_mut(),cx)?;pending(sibling.as_mut(),cx)?;Poll::Ready(Ok::<_,wasmtime::Error>(()))}).await?;
      {let mut t=trace.lock().unwrap();if t.polled.contains(&20)&&!t.released.contains(&20){t.released.insert(20);for w in t.wakers.drain(..){w.wake();}}if t.polled.contains(&10){entered=true;}}
      if entered{break;}yield_to_store().await;
     }
     wasmtime::ensure!(entered,"valid Source call did not reach Pending after invalid-argument checks");
     {let t=trace.lock().unwrap();wasmtime::ensure!(t.guarded==vec![(row,if invalid{if row==11{6}else{27}}else{0})],"each control/invalid case must execute exactly one matching Native order witness");wasmtime::ensure!(t.entered==[(30,sibling_value,sibling_label.clone()),(20,value,label.clone()),(10,value,label.clone())],"invalid arguments reached Source provider/Native entry or reordered calls");wasmtime::ensure!(t.opened==[(first,value,0),(first+1,sibling_value,0),(first+2,value,0),(first+3,value,0),(first+4,value,0),(first+5,value,1)],"Source constructor values/contexts or identity changed");wasmtime::ensure!(t.dropped==[(first+4,value,0),(first+2,value,0)]&&t.live.len()==4&&!t.released.contains(&30),"invalid arguments moved/closed backing or retired sibling");}
     accessor.with(|mut a|a.as_context_mut().gc(None))?;
     wasmtime::ensure!(retained.call_concurrent(accessor,(10,)).await?.0==Ok(value)&&provider_retained.call_concurrent(accessor,(10,)).await?.0==Ok(value),"nested Source local scopes expired while Pending");
     release_event(&trace,10);let reply=target.await?.0;wasmtime::ensure!(reply==(value,label.clone()),"independently decoded target wide/Unicode/NUL changed");
     let mut after=[0;2];for(i,c)in counters.iter().enumerate(){after[i]=c.call_concurrent(accessor,()).await?.0;}let delta=std::array::from_fn::<_,2,_>(|i|after[i].checked_sub(before[i]).unwrap());wasmtime::ensure!(delta[0]>0&&delta[1]==2,"actual allocator counters must count exactly the two valid target frames");
     if invalid{wasmtime::ensure!(Some(delta)==control_delta,"invalid argument added actual canonical allocations or frames: {delta:?} vs {control_delta:?}");}else{control_delta=Some(delta);}
     let reads=trace.lock().unwrap().reads.len();wasmtime::ensure!(retained.call_concurrent(accessor,(10,)).await?.0==Err("expired".into())&&provider_retained.call_concurrent(accessor,(10,)).await?.0==Err("expired".into()),"consumer/provider target view survived actual scope retirement");wasmtime::ensure!(trace.lock().unwrap().reads.len()==reads,"expired target reached Source provider Native read");
     wasmtime::ensure!(retained.call_concurrent(accessor,(30,)).await?.0==Ok(sibling_value)&&provider_retained.call_concurrent(accessor,(30,)).await?.0==Ok(sibling_value),"target retirement expired sibling scopes");
     wasmtime::ensure!(read.call_concurrent(accessor,(a,)).await?.0==value&&identity.call_concurrent(accessor,(a,)).await?.0==first,"caller Source owner identity/data changed before its real drop");
     if let Some((c,p))=canonical_before{wasmtime::ensure!(consumer_stats[0].call_concurrent(accessor,()).await?.0==c&&provider_stats[0].call_concurrent(accessor,()).await?.0==p,"target retirement did not restore actual canonical memory to Pending-sibling baseline");}
     a.resource_drop_concurrent(accessor).await?;accessor.with(|mut a|a.as_context_mut().gc(None))?;
     {let t=trace.lock().unwrap();wasmtime::ensure!(t.dropped==[(first+4,value,0),(first+2,value,0),(first+3,value,0),(first+5,value,1),(first,value,0)]&&t.live==[(first+1,(sibling_value,0))].into_iter().collect(),"target Source destruction was not exact/independent of Pending sibling");wasmtime::ensure!(t.returned==[20,10]&&t.io_drops==[20,10]&&!t.released.contains(&30),"target cleanup retired sibling I/O");}
     if observe{let pool=provider_stats[3].call_concurrent(accessor,()).await?.0;wasmtime::ensure!(pool>>32==1&&pool&0xffff_ffff<=6,"only Source sibling backing must remain");wasmtime::ensure!(consumer_stats[1].call_concurrent(accessor,()).await?.0&0xffff_ffff==1,"only sibling imported operation must remain");}
     release_event(&trace,30);let reply=sibling.await?.0;wasmtime::ensure!(reply==(sibling_value,sibling_label.clone()),"independently decoded Source sibling result changed");
     let reads=trace.lock().unwrap().reads.len();wasmtime::ensure!(retained.call_concurrent(accessor,(30,)).await?.0==Err("expired".into())&&provider_retained.call_concurrent(accessor,(30,)).await?.0==Err("expired".into()),"sibling scopes did not expire");wasmtime::ensure!(trace.lock().unwrap().reads.len()==reads,"expired sibling entered Native read");
     b.resource_drop_concurrent(accessor).await?;println!("local-arguments-rejection observed={observe} row={row} invalid={invalid} Native-witnesses=1 actual-order-code={}",if invalid{if row==11{6}else{27}}else{0});println!("local-arguments-allocation observed={observe} row={row} invalid={invalid} canonical-delta={} frame-delta={} Source-owned-backing=true source-order=true expired-consumer-provider-views=true pending-sibling-through-target-drop=true",delta[0],delta[1]);Ok::<_,wasmtime::Error>(())
    })).and_then(|r|r);
                healthy!(result);
                healthy!(store.gc(None));
                {
                    let t = trace.lock().unwrap();
                    assert!(t.live.is_empty());
                    assert_eq!(
                        t.dropped,
                        [
                            (first + 4, value, 0),
                            (first + 2, value, 0),
                            (first + 3, value, 0),
                            (first + 5, value, 1),
                            (first, value, 0),
                            (first + 1, sibling_value, 0)
                        ]
                    );
                    assert_eq!(t.returned, [20, 10, 30]);
                    assert_eq!(t.io_drops, [20, 10, 30]);
                }
                if observe {
                    for (i, f) in consumer_stats.iter().enumerate() {
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= if i == 1 { 64 } else { 2 });
                        if i == 0 {
                            assert_eq!(n, 0);
                        }
                    }
                    for (i, f) in provider_stats.iter().enumerate() {
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        if i == 3 {
                            assert_eq!(n >> 32, 0);
                            assert!(n & 0xffff_ffff <= 6);
                        } else {
                            assert_eq!(n & 0xffff_ffff, 0);
                            assert!(n >> 32 <= if i == 1 { 64 } else { 2 });
                            if i == 0 {
                                assert_eq!(n, 0);
                            }
                        }
                    }
                    for f in &drivers {
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
            }
        }
        println!(
            "local-arguments observed={observe} invalid-cases={CASES} paired-commands={} caller-Source-destructors={} callee-Source-destructors={} all-Source-destructors={} Native-IO={} checked-Pending-GC={} checked-return-GC={} actual-Source-provider=true actual-Source-consumer=true extra-transfer-allocations=0 source-order=true Source-map-identity=true pool-slots<=6 live=0",
            2 * CASES,
            4 * CASES,
            8 * CASES,
            12 * CASES,
            6 * CASES,
            4 * CASES,
            2 * CASES
        );
    }
}
