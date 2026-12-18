//! Original Suss context retention across externally Pending calls and cleanup.
//! MIT OR Apache-2.0. Counters measure local canonical references, not global refs.
use super::source_sdk::{drive, engine};
use super::*;
use std::{
    collections::BTreeSet,
    future::Future,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Linker},
};
const SOURCE: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(def held (atom {})) (def tasks (atom {})) (def stages (atom {}))
(defn stage [ticket] (get @stages ticket 0))
(defn inspect [ticket]
 (try (suss.result/ok (suss.error-context/debug-message (get @held ticket)))
  (catch :default error (suss.result/err "closed"))))
(defn cancel-task [ticket]
 (let [before (stage ticket) accepted (suss.async/cancel! (get @tasks ticket))]
  (list accepted before (stage ticket))))
(defn child [ticket mode label wide signed]
 (future
  (let [value (suss.error-context/new label) klass (type value) request (host/wait ticket)]
   (swap! held assoc ticket value) (swap! stages assoc ticket 0)
   (try
    (await request)
    (when-not (= label (suss.error-context/debug-message value)) (throw "context changed after Pending"))
    (case mode 1 (suss.result/err label) 2 (throw "ordinary Source error") (suss.result/ok (list ticket wide signed label)))
    (finally
     (suss.async/cancel! request)
     (swap! stages assoc ticket 1)
     (await (host/wait (+ ticket 100)))
     (when-not (and (identical? klass (type value)) (= label (suss.error-context/debug-message value)))
      (throw "context changed during awaited cleanup"))
     (suss.error-context/close! value) (suss.error-context/close! value)
     (swap! stages assoc ticket 2))))))
(defn run [ticket mode label wide signed]
 (future
  (let [task (child ticket mode label wide signed)]
   (swap! tasks assoc ticket task)
   (try (await task) (catch :default error (suss.result/err "caught"))))))"#;
const WIT: &str = "package test:context-pending;world api {type context=error-context;import wait:async func(ticket:u32)->bool;export run:async func(ticket:u32,mode:u32,label:string,wide:u64,signed:s64)->result<tuple<u32,u64,s64,string>,string>;export inspect:func(ticket:u32)->result<string,string>;export cancel-task:func(ticket:u32)->tuple<bool,u32,u32>;export stage:func(ticket:u32)->u32;}";
#[derive(Default, Debug)]
struct Trace {
    started: BTreeSet<u32>,
    polled: BTreeSet<u32>,
    released: BTreeSet<u32>,
    returned: Vec<u32>,
    disposed: Vec<u32>,
    wakers: Vec<Waker>,
}
type Shared = Arc<Mutex<Trace>>;
struct Io(u32, Shared);
impl Drop for Io {
    fn drop(&mut self) {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .disposed
            .push(self.0);
    }
}
fn linker() -> Linker<Shared> {
    let mut l = Linker::<Shared>::new(engine());
    l.root()
        .func_wrap_concurrent("wait", |accessor, (ticket,): (u32,)| {
            let (trace, gc) = accessor.with(|mut a| {
                let mut cx = a.as_context_mut();
                (cx.data().clone(), cx.gc(None))
            });
            assert!(trace.lock().unwrap().started.insert(ticket));
            let io = Io(ticket, trace.clone());
            Box::pin(async move {
                gc?;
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
fn pending<F, T>(f: Pin<&mut F>, cx: &mut Context<'_>) -> wasmtime::Result<()>
where
    F: Future<Output = wasmtime::Result<T>> + ?Sized,
{
    match f.poll(cx) {
        Poll::Pending => Ok(()),
        Poll::Ready(Err(e)) => Err(e),
        Poll::Ready(Ok(_)) => Err(wasmtime::Error::msg(
            "context operation completed before external release",
        )),
    }
}
// A Ready-only host loop does not hand control back to the Store scheduler.
async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await
}
fn release(t: &Shared, ticket: u32) {
    let mut t = t.lock().unwrap();
    assert!(t.released.insert(ticket));
    for w in t.wakers.drain(..) {
        w.wake();
    }
}
#[test]
fn contexts_survive_pending_gc_outcomes_and_source_cancellation_through_awaited_cleanup() {
    let scopes = super::context_scopes();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-pending.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-pending.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-pending compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }],
            exports: ["run", "inspect", "cancel-task", "stage"]
                .into_iter()
                .map(|n| (n.into(), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let observed = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&original),
    );
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        let name = format!("error-context-pending-observed-{observe}");
        std::fs::write(output.join(format!("{name}.wasm")), &bytes).unwrap();
        println!(
            "error-context-pending artifact={name} bytes={} sha256={:x}",
            bytes.len(),
            Sha256::digest(&bytes)
        );
        let c = Component::new(engine(), &bytes).unwrap();
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(engine(), trace.clone());
        store.set_fuel(200_000_000).unwrap();
        macro_rules! healthy {($v:expr)=>{match $v {Ok(v)=>v,Err(e)=>{drop(store);let t=trace.lock().unwrap_or_else(std::sync::PoisonError::into_inner);panic!("context Pending entire failed Store consumed before Native-only trace: {e:#}; trace={t:?}")}}};}
        let instance = healthy!(drive(linker().instantiate_async(&mut store, &c)));
        let run=healthy!(instance.get_typed_func::<(u32,u32,String,u64,i64),(Result<(u32,u64,i64,String),String>,)>(&mut store,"run"));
        let inspect = healthy!(
            instance.get_typed_func::<(u32,), (Result<String, String>,)>(&mut store, "inspect")
        );
        let cancel = healthy!(
            instance.get_typed_func::<(u32,), ((bool, u32, u32),)>(&mut store, "cancel-task")
        );
        let stage = healthy!(instance.get_typed_func::<(u32,), (u32,)>(&mut store, "stage"));
        let stats = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "error-context-stats")
                .unwrap()
        });
        let drops = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "error-context-drops")
                .unwrap()
        });
        let memory = observe.then(|| {
            instance
                .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                .unwrap()
        });
        for scope in 0..scopes {
            if scope != 0 && scope % 1_000 == 0 {
                println!(
                    "error-context-stress profile=error_context_pending.rs observed={observe} completed-scopes={scope} expected-scopes={scopes}"
                );
            }
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(200_000_000).unwrap();
            let mode = scope % 4;
            let first = (scope / 4 % 2) as usize;
            let last = 1 - first;
            let tickets = [10u32, 20];
            let label = match scope % 3 {
                0 => String::new(),
                1 => format!("context:{scope}:λ🦀\0é"),
                _ => format!("雪\0{scope}"),
            };
            let wide = u64::MAX - u64::from(scope) * 19;
            let signed = i64::MIN + i64::from(scope) * 37;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut a =
                    pin!(run.call_concurrent(accessor, (10, mode, label.clone(), wide, signed)));
                let mut b =
                    pin!(run.call_concurrent(accessor, (20, 0, label.clone(), wide, signed)));
                let mut both = false;
                for _ in 0..32 {
                    std::future::poll_fn(|cx| {
                        pending(a.as_mut(), cx)?;
                        pending(b.as_mut(), cx)?;
                        Poll::Ready(Ok::<_, wasmtime::Error>(()))
                    })
                    .await?;
                    yield_once().await;
                    stage.call_concurrent(accessor, (10,)).await?;
                    if trace.lock().unwrap().polled.len() == 2 {
                        both = true;
                        break;
                    }
                }
                wasmtime::ensure!(both, "two context calls never became externally Pending");
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                for ticket in tickets {
                    wasmtime::ensure!(
                        inspect.call_concurrent(accessor, (ticket,)).await?.0 == Ok(label.clone()),
                        "Pending context message changed"
                    );
                }
                // Only ticket10 is cancellable; ticket20 independently covers normal success.
                for i in [first, last] {
                    let ticket = tickets[i];
                    if i == 0 && mode == 3 {
                        wasmtime::ensure!(
                            cancel.call_concurrent(accessor, (ticket,)).await?.0 == (true, 0, 0),
                            "Source cancellation ran inline or rejected"
                        );
                        let duplicate = cancel.call_concurrent(accessor, (ticket,)).await?.0;
                        wasmtime::ensure!(
                            !duplicate.0 && duplicate.1 == duplicate.2,
                            "duplicate cancellation changed outcome/ran inline"
                        );
                    } else {
                        release(&trace, ticket);
                    }
                    let mut cleanup = false;
                    for _ in 0..32 {
                        std::future::poll_fn(|cx| {
                            if i == 0 {
                                pending(a.as_mut(), cx)?
                            } else {
                                pending(b.as_mut(), cx)?
                            }
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        })
                        .await?;
                        yield_once().await;
                        stage.call_concurrent(accessor, (ticket,)).await?;
                        if trace.lock().unwrap().polled.contains(&(ticket + 100)) {
                            cleanup = true;
                            break;
                        }
                    }
                    wasmtime::ensure!(
                        cleanup,
                        "awaited context cleanup never became externally Pending"
                    );
                    accessor.with(|mut a| a.as_context_mut().gc(None))?;
                    wasmtime::ensure!(
                        stage.call_concurrent(accessor, (ticket,)).await?.0 == 1,
                        "context cleanup stage changed"
                    );
                    wasmtime::ensure!(
                        inspect.call_concurrent(accessor, (ticket,)).await?.0 == Ok(label.clone()),
                        "context disposed before awaited cleanup acknowledgment"
                    );
                    release(&trace, ticket + 100);
                    let value = if i == 0 {
                        a.as_mut().await?.0
                    } else {
                        b.as_mut().await?.0
                    };
                    let expected = if i == 0 {
                        match mode {
                            1 => Err(label.clone()),
                            2 | 3 => Err("caught".into()),
                            _ => Ok((ticket, wide, signed, label.clone())),
                        }
                    } else {
                        Ok((ticket, wide, signed, label.clone()))
                    };
                    wasmtime::ensure!(
                        value == expected,
                        "Native exact context outcome changed: {value:?} vs {expected:?}"
                    );
                    wasmtime::ensure!(
                        stage.call_concurrent(accessor, (ticket,)).await?.0 == 2,
                        "context cleanup did not retire"
                    );
                    wasmtime::ensure!(
                        inspect.call_concurrent(accessor, (ticket,)).await?.0
                            == Err("closed".into()),
                        "closed alias remained usable"
                    );
                    if i == first {
                        let sibling = tickets[last];
                        wasmtime::ensure!(
                            inspect.call_concurrent(accessor, (sibling,)).await?.0
                                == Ok(label.clone()),
                            "first context retirement disposed sibling"
                        );
                        std::future::poll_fn(|cx| {
                            if last == 0 {
                                pending(a.as_mut(), cx)?
                            } else {
                                pending(b.as_mut(), cx)?
                            }
                            Poll::Ready(Ok::<_, wasmtime::Error>(()))
                        })
                        .await?;
                    }
                }
                Ok::<_, wasmtime::Error>(())
            }))
            .and_then(|r| r);
            healthy!(result);
            healthy!(store.gc(None));
            if let Some(f) = stats {
                let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                assert_eq!((n >> 32, n & 0xffffffff), (u64::from(scope + 1) * 2, 0));
            }
            if let Some(f) = drops {
                assert_eq!(
                    healthy!(drive(f.call_async(&mut store, ()))).0,
                    u64::from(scope + 1) * 2
                );
            }
            if let Some(f) = memory {
                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
            }
            let t = trace.lock().unwrap();
            assert_eq!(t.started.len(), 4);
            assert_eq!(t.disposed.len(), 4);
            assert_eq!(t.returned.len(), if mode == 3 { 3 } else { 4 });
        }
        let refs = u64::from(scopes) * 2;
        let cancellations = scopes / 4;
        let operations = u64::from(scopes) * 4;
        println!(
            "error-context-pending observed={observe} overlapping-pairs={scopes} local-context-refs={refs} actual-canonical-context-drop-calls={refs} Native-IO-operations={operations} externally-pending-body=true externally-pending-cleanup=true GC-while-pending=true source-cancel={cancellations} normal-typed-caught=true exact-wide-signed-Unicode-NUL-empty-Native-decode=true unrelated-Pending-sibling-survives=true local-live-end=0 buffer-end=0 canonical-event6-ACK-unassessed=true global-refcounts-unassessed=true"
        );
    }
}
