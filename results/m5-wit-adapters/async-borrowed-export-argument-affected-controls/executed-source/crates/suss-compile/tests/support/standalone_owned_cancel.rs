//! Real canonical cancellation of pure source work with zero async imports.
use super::*;
use std::{collections::BTreeMap, sync::Mutex};
const PROVIDER: &str = "test:standalone-owned-cancel/storage@1.0.0";
const WIT: &str = r#"package test:standalone-owned-cancel@1.0.0;
interface storage {resource counter {constructor(value:u64);read:func()->u64;identity:func()->u32;}}
world api {import storage;use storage.{counter};
 export run:async func(value:own<counter>,ticket:u32)->own<counter>;
 export run-alt:async func(value:own<counter>,ticket:u32)->own<counter>;
 export root-status:func()->u32;
 export cleanup-count:func()->u32;
 export stale:func()->bool;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def target-root nil) (def started false) (def kept nil) (def cleanups 0)
(defn spin [n] (future (if (== n 0) nil (await (spin (dec n))))))
(defn root-status [] (if (nil? target-root) 99 (if started (suss.internal.async/status target-root) 98)))
(defn cleanup-count [] cleanups)
(defn stale [] (try (do (suss.resource/close! kept) false) (catch :default error true)))
(defn invoke [owner ticket]
 (if (== ticket 1) (do (set! started false) (set! cleanups 0) (set! kept owner)) nil)
 (let [returned (atom false)
       task (future
             (try
              (host/read owner)
              (if (== ticket 1) (set! started true) nil)
              (await (spin 32))
              (host/read owner)
              (reset! returned true)
              owner
              (finally
               (if @returned nil
                (do
                 (set! cleanups (+ cleanups 1))
                 (await (spin 4))
                 (suss.resource/close! owner))))))]
  (if (== ticket 1) (set! target-root task) nil)
  task))
(defn run [owner ticket] (invoke owner ticket))
(defn run-alt [owner ticket] (invoke owner ticket))"#;
#[derive(Default, Debug)]
struct Trace {
    next: u32,
    live: BTreeMap<u32, (u64, usize)>,
    reads: Vec<u32>,
    attempts: Vec<u32>,
    drops: Vec<u32>,
    requested: bool,
    acknowledgments: u32,
}
struct Owner {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Owner {
    fn drop(&mut self) {
        let mut trace = self.trace.lock().unwrap();
        assert!(trace.live.remove(&self.id).is_some());
        trace.drops.push(self.id);
    }
}
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
    peak: u32,
}
fn linker() -> Linker<State> {
    let mut linker = Linker::<State>::new(engine());
    let mut provider = linker.instance(PROVIDER).unwrap();
    provider
        .resource(
            "counter",
            ResourceType::host::<Box<Owner>>(),
            |mut context: StoreContextMut<'_, State>, rep| {
                let owner = context
                    .data_mut()
                    .table
                    .delete(Resource::<Box<Owner>>::new_own(rep))?;
                context.data().trace.lock().unwrap().attempts.push(owner.id);
                drop(owner);
                Ok(())
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[constructor]counter",
            |mut context: StoreContextMut<'_, State>, (value,): (u64,)| {
                let trace = context.data().trace.clone();
                let id = {
                    let mut t = trace.lock().unwrap();
                    t.next += 1;
                    t.next
                };
                let owner = Box::new(Owner {
                    id,
                    value,
                    trace: trace.clone(),
                });
                let address = (&*owner as *const Owner) as usize;
                trace.lock().unwrap().live.insert(id, (value, address));
                let handle = context.data_mut().table.push(owner)?;
                context.data_mut().peak = context.data().peak.max(handle.rep());
                Ok((handle,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.read",
            |context: StoreContextMut<'_, State>, (handle,): (Resource<Box<Owner>>,)| {
                assert!(!handle.owned());
                let owner = context.data().table.get(&handle)?;
                let mut trace = context.data().trace.lock().unwrap();
                assert_eq!(
                    trace.live[&owner.id],
                    (owner.value, (&**owner as *const Owner) as usize)
                );
                trace.reads.push(owner.id);
                Ok((owner.value,))
            },
        )
        .unwrap();
    provider
        .func_wrap(
            "[method]counter.identity",
            |context: StoreContextMut<'_, State>, (handle,): (Resource<Box<Owner>>,)| {
                Ok((context.data().table.get(&handle)?.id,))
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap(
            "cancel-requested",
            |context: StoreContextMut<'_, State>, (): ()| {
                context.data().trace.lock().unwrap().requested = true;
                Ok(())
            },
        )
        .unwrap();
    linker
        .root()
        .func_wrap("ack", |context: StoreContextMut<'_, State>, (): ()| {
            let mut trace = context.data().trace.lock().unwrap();
            assert!(trace.requested);
            assert_eq!(trace.attempts, [1]);
            assert_eq!(trace.drops, [1]);
            assert_eq!(trace.live.keys().copied().collect::<Vec<_>>(), [2]);
            assert_eq!(
                trace.reads.iter().filter(|id| **id == 2).count(),
                1,
                "sibling remains Pending on source work before its second read"
            );
            trace.acknowledgments += 1;
            Ok(())
        })
        .unwrap();
    linker
}
fn engine() -> &'static Engine {
    static ENGINE: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model_async(true)
            .wasm_component_model_implements(true)
            .wasm_component_model_async_stackful(false)
            .wasm_component_model_more_async_builtins(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
fn compile(body_work: u32, cleanup_work: u32) -> Vec<u8> {
    compile_source(
        &SOURCE
            .replace("(spin 32)", &format!("(spin {body_work})"))
            .replace("(spin 4)", &format!("(spin {cleanup_work})")),
    )
}
fn compile_source(program: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, program).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{PROVIDER}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        exports: ["run", "run-alt", "root-status", "cleanup-count", "stale"]
            .into_iter()
            .map(|name| (name.into(), Symbol::namespaced("app", name)))
            .collect(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-source-work-cancel compiler-source-sha256={} sync-mappings=3 async-mappings=0",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn modules(bytes: &[u8]) -> Vec<&[u8]> {
    let (mut depth, mut result) = (0, vec![]);
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    result.push(
                        &bytes[usize::try_from(unchecked_range.start).unwrap()
                            ..usize::try_from(unchecked_range.end).unwrap()],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    result
}
fn compose(source: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let template = include_bytes!("../fixtures/canonical_standalone_owned_cancel.wasm");
    artifact("standalone-source-cancel-template", template);
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut inserted) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    result.section(&RawSection { id, data: source });
                    inserted += 1;
                } else {
                    result.section(&RawSection {
                        id,
                        data: &template[usize::try_from(range.start).unwrap()
                            ..usize::try_from(range.end).unwrap()],
                    });
                }
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(inserted, 1);
    let result = result.finish();
    assert_eq!(modules(&result), modules(template));
    assert_eq!(modules(template).len(), 2);
    assert_eq!(
        result
            .windows(source.len())
            .filter(|bytes| *bytes == source)
            .count(),
        1
    );
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&result)
        .unwrap();
    result
}
fn member(
    instance: wasmtime::component::Instance,
    store: &mut Store<State>,
    name: &str,
) -> wasmtime::component::ComponentExportIndex {
    let view = instance
        .get_export_index(&mut *store, None, "source-view")
        .unwrap();
    instance.get_export_index(store, Some(&view), name).unwrap()
}
#[test]
fn canonical_event6_cancels_source_work_and_awaits_cleanup_before_ack_without_async_imports() {
    let large = std::env::var_os("SUSS_STANDALONE_CANCEL_HIGH_WORK").is_some();
    let (body_work, cleanup_work, scopes, fuel) = if large {
        (128, 16, 1u32, 1_000_000_000u64)
    } else {
        (32, 4, 16u32, 100_000_000u64)
    };
    let original = compile(body_work, cleanup_work);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, source) in [(false, original), (true, observed)] {
        if large && observe {
            continue;
        }
        artifact(
            &format!("standalone-source-cancel-source-observed-{observe}"),
            &source,
        );
        let source_component = Component::new(engine(), &source).unwrap();
        assert_eq!(
            source_component
                .component_type()
                .imports(engine())
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            [PROVIDER]
        );
        let bytes = compose(&source);
        artifact(
            &format!("standalone-source-cancel-caller-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(
            engine(),
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
                peak: 0,
            },
        );
        store.set_fuel(fuel).unwrap();
        let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
        let same = instance
            .get_typed_func::<(u32,), (Resource<Box<Owner>>,)>(&mut store, "cancel-same")
            .unwrap();
        let different = instance
            .get_typed_func::<(u32,), (Resource<Box<Owner>>,)>(&mut store, "cancel-different")
            .unwrap();
        let i = member(instance, &mut store, "root-status");
        let status = instance
            .get_typed_func::<(), (u32,)>(&mut store, i)
            .unwrap();
        let i = member(instance, &mut store, "cleanup-count");
        let cleanup = instance
            .get_typed_func::<(), (u32,)>(&mut store, i)
            .unwrap();
        let i = member(instance, &mut store, "stale");
        let stale = instance
            .get_typed_func::<(), (bool,)>(&mut store, i)
            .unwrap();
        for distinct in [false, true] {
            if large && distinct {
                continue;
            }
            for scope in 0..scopes {
                store.set_fuel(fuel).unwrap();
                {
                    let mut t = trace.lock().unwrap();
                    assert!(t.live.is_empty());
                    *t = Trace::default();
                }
                let owner = match drive_cancel(
                    (if distinct { different } else { same }).call_async(&mut store, (scope,)),
                    if large { 120 } else { 30 },
                ) {
                    Ok((owner,)) => owner,
                    Err(error) => {
                        drop(store);
                        panic!(
                            "standalone cancel failed Store consumed; Rust-only trace={:?}; error={error:#}",
                            trace.lock().unwrap()
                        );
                    }
                };
                if scope < 2 {
                    println!(
                        "standalone-source-cancel-progress observed={observe} distinct={distinct} scope={scope} fuel-used={}",
                        fuel - store.get_fuel().unwrap()
                    );
                }
                let expected = [
                    u64::MAX - 17,
                    (1u64 << 63) + 11,
                    9_007_199_254_740_995,
                    1,
                    88,
                    1024,
                    57,
                ][scope as usize % 7];
                {
                    let owner = store.data().table.get(&owner).unwrap();
                    let t = trace.lock().unwrap();
                    assert_eq!(owner.id, 2);
                    assert_eq!(owner.value, expected);
                    assert_eq!(
                        t.live[&2],
                        (owner.value, (&**owner as *const Owner) as usize)
                    );
                    assert_eq!(t.acknowledgments, 1);
                    assert_eq!(t.attempts, [1]);
                    assert_eq!(t.drops, [1]);
                    assert_eq!(t.reads.iter().filter(|id| **id == 1).count(), 1);
                    assert_eq!(t.reads.iter().filter(|id| **id == 2).count(), 2);
                }
                assert_eq!(drive(status.call_async(&mut store, ())).unwrap().0, 3);
                assert_eq!(drive(cleanup.call_async(&mut store, ())).unwrap().0, 1);
                assert!(drive(stale.call_async(&mut store, ())).unwrap().0);
                drop(store.data_mut().table.delete(owner).unwrap());
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                assert!(store.data().peak <= 1);
                {
                    let t = trace.lock().unwrap();
                    assert!(t.live.is_empty());
                    assert_eq!(t.attempts, [1]);
                    assert_eq!(t.drops, [1, 2]);
                }
                if observe {
                    for name in [
                        "canonical-stats",
                        "async-ownership-stats",
                        "owned-result-stats",
                    ] {
                        let i = member(instance, &mut store, name);
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, i)
                            .unwrap();
                        assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                    }
                    for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                        let i = member(instance, &mut store, name);
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, i)
                            .unwrap();
                        assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
            }
            println!(
                "standalone-source-cancel observed={observe} distinct={distinct} scopes={scopes} body-work={body_work} cleanup-work={cleanup_work} real-event6=true body-Pending=true source-finally-await=true close-before-ack=true sibling-Pending-at-ack=true exact-sibling-owner-return=true source-drops={scopes} caller-drops={scopes} all-roots=0-if-observed no-async-imports=true no-provider-io=true"
            );
        }
    }
}

fn drive_cancel<F: std::future::Future>(future: F, seconds: u64) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "bounded cancellation did not finish"
                );
                std::thread::yield_now();
            }
        }
    }
}

#[path = "async_owned_fault_injection.rs"]
mod fault_injection;

fn fault_source(cleanup: bool) -> String {
    format!(
        r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn spin [n] (future (if (== n 0) nil (await (spin (dec n))))))
(defn root-status [] 0) (defn cleanup-count [] 0) (defn stale [] false)
(defn run [owner ticket]
 (future
  (try
   (host/read owner)
   (await (spin (if (== ticket 1) 8 128)))
   (host/read owner)
   {close}
   owner
   (catch :default error (host/open 123)))))
(defn run-alt [owner ticket] (run owner ticket))"#,
        close = if cleanup {
            "(suss.resource/close! owner)"
        } else {
            "nil"
        }
    )
}

fn fault_linker(mode: &str) -> Linker<State> {
    let mut linker = linker();
    linker.allow_shadowing(true);
    if mode == "native-read" {
        linker
            .instance(PROVIDER)
            .unwrap()
            .func_wrap(
                "[method]counter.read",
                |context: StoreContextMut<'_, State>, (handle,): (Resource<Box<Owner>>,)| {
                    assert!(!handle.owned());
                    let owner = context.data().table.get(&handle)?;
                    let mut t = context.data().trace.lock().unwrap();
                    assert_eq!(
                        t.live[&owner.id],
                        (owner.value, (&**owner as *const Owner) as usize)
                    );
                    t.reads.push(owner.id);
                    if owner.id == 1 && t.reads.iter().filter(|id| **id == 1).count() == 2 {
                        return Err(wasmtime::Error::msg("standalone-owned-native-read-fault"));
                    }
                    Ok((owner.value,))
                },
            )
            .unwrap();
    } else if mode == "native-close" {
        linker
            .instance(PROVIDER)
            .unwrap()
            .resource(
                "counter",
                ResourceType::host::<Box<Owner>>(),
                |context: StoreContextMut<'_, State>, rep| {
                    let owner = context
                        .data()
                        .table
                        .get(&Resource::<Box<Owner>>::new_borrow(rep))?;
                    context.data().trace.lock().unwrap().attempts.push(owner.id);
                    // Backing stays in the native table until the entire Store is consumed.
                    Err(wasmtime::Error::msg("standalone-owned-native-close-fault"))
                },
            )
            .unwrap();
    }
    linker
}

fn fault_owner(store: &mut Store<State>, id: u32, value: u64) -> Resource<Box<Owner>> {
    let trace = store.data().trace.clone();
    let owner = Box::new(Owner {
        id,
        value,
        trace: trace.clone(),
    });
    {
        let mut t = trace.lock().unwrap();
        assert_eq!(t.next + 1, id);
        t.next = id;
        assert!(
            t.live
                .insert(id, (value, (&*owner as *const Owner) as usize))
                .is_none()
        );
    }
    store.data_mut().table.push(owner).unwrap()
}

#[test]
fn standalone_native_and_vm_faults_consume_pending_sibling_before_rust_trace() {
    let production = compile_source(&fault_source(false));
    let cleanup = compile_source(&fault_source(true));
    for mode in [
        "native-read",
        "vm-export-allocation",
        "vm-export-write",
        "vm-export-commit",
        "native-close",
    ] {
        let production = if mode == "native-close" {
            &cleanup
        } else {
            &production
        };
        artifact(&format!("standalone-fault-{mode}-production"), production);
        let after_calls = match mode {
            "vm-export-allocation" => Some(1),
            "vm-export-write" => Some(2),
            "vm-export-commit" => Some(3),
            _ => None,
        };
        let original = if let Some(after_calls) = after_calls {
            let (bytes, function) =
                fault_injection::trap_codec(production, "return-result", after_calls, 2);
            println!(
                "standalone-fault-injection mode={mode} codec=0 function={function} after-calls={after_calls} original-instructions-retained=true one-real-unreachable=true"
            );
            bytes
        } else {
            production.clone()
        };
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("standalone-fault-{mode}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            assert_eq!(
                component
                    .component_type()
                    .imports(engine())
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
                [PROVIDER]
            );
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    peak: 0,
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let instance =
                drive(fault_linker(mode).instantiate_async(&mut store, &component)).unwrap();
            let run = instance
                .get_typed_func::<(Resource<Box<Owner>>, u32), (Resource<Box<Owner>>,)>(
                    &mut store, "run",
                )
                .unwrap();
            let a_owner = fault_owner(&mut store, 1, u64::MAX - 17);
            let b_owner = fault_owner(&mut store, 2, 9_007_199_254_740_995);
            let result = drive(store.run_concurrent(async |accessor| {
                let mut b = std::pin::pin!(run.call_concurrent(accessor, (b_owner, 2)));
                let mut a = std::pin::pin!(run.call_concurrent(accessor, (a_owner, 1)));
                std::future::poll_fn(|cx| {
                    assert!(b.as_mut().poll(cx).is_pending());
                    assert!(a.as_mut().poll(cx).is_pending());
                    let t = trace.lock().unwrap();
                    if t.reads.contains(&1) && t.reads.contains(&2) {
                        Poll::Ready(())
                    } else {
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                })
                .await;
                let _ = a.await?;
                Err::<(), _>(wasmtime::Error::msg(
                    "standalone fault did not abort target",
                ))
            }))
            .and_then(|result| result);
            // No source recovery, observation, GC or diagnostic guest entry after fault.
            drop(store);
            let message = format!("{:#}", result.unwrap_err());
            let t = trace.lock().unwrap();
            println!(
                "standalone-failed-store-consumed mode={mode} observed={observe} reads={:?} canonical={:?} backing={:?} live={:?} next={} error={message}",
                t.reads, t.attempts, t.drops, t.live, t.next
            );
            assert!(!message.contains("standalone fault did not abort target"));
            if mode.starts_with("native-") {
                assert!(
                    message.contains(&format!("standalone-owned-{mode}-fault")),
                    "{message}"
                );
            } else {
                assert!(
                    message.contains("unreachable"),
                    "actual VM trap required: {message}"
                );
            }
            assert_eq!(
                t.next, 2,
                "source catch must never run its recovery constructor"
            );
            assert!(t.live.is_empty());
            let mut drops = t.drops.clone();
            drops.sort();
            assert_eq!(drops, [1, 2]);
            assert_eq!(t.reads.iter().filter(|id| **id == 1).count(), 2);
            assert_eq!(
                t.reads.iter().filter(|id| **id == 2).count(),
                1,
                "sibling remains Pending before second source read"
            );
            assert_eq!(
                t.attempts,
                if mode == "native-close" {
                    vec![1]
                } else {
                    vec![]
                }
            );
        }
    }
}
