//! Task-local lexical ownership on the public file-AOT route.
//! Original Suss tests, MIT OR Apache-2.0.
use super::*;

const SYNC: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await]]))
(defn run [value ticket]
  (future
    (let [child (suss.resource/call-with-scope
                  (fn []
                    (let [owner (host/open value)]
                      (if (try (host/read-async owner ticket) false (catch :default e true))
                        (future (try (host/read owner) (catch :default e value)))
                        (throw "synchronous borrow escaped")))))]
      (await child))))"#;

const TASK: &str = r#"(ns app (:require [host] [suss.async])
  (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(defn run [value ticket]
  (future
    (let [owner (call-with-task-scope
                  (fn []
                    (let [first-owner (host/open value)
                          second-owner (host/open value)
                          operation (host/read-async second-owner ticket)]
                      (if (and (== (await operation) value)
                               (== (host/read first-owner) value))
                        second-owner
                        (throw "scope lost a live owner")))))]
      (if (try (host/read owner) false (catch :default e true))
        value
        (throw "escaped owner remained live")))))"#;

#[test]
fn synchronous_scope_still_expires_before_a_returned_child_runs() {
    check("synchronous-scope", SYNC, false)
}

#[test]
fn task_scope_keeps_owners_through_pending_io_then_closes_before_escape() {
    check("task-scope", TASK, true)
}

fn check(label: &str, source: &str, pending: bool) {
    let bytes = compile_case(source, false, Some(label));
    artifact(label, &bytes);
    let component = Component::new(engine(), bytes).unwrap();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let mut store = Store::new(
        engine(),
        State {
            table: ResourceTable::new(),
            trace: trace.clone(),
            next: 1,
            peak_rep: 0,
        },
    );
    let value = u64::MAX - 45;
    let ticket = 10;
    let result = (|| -> wasmtime::Result<_> {
        store.set_fuel(100_000_000)?;
        let instance = drive(borrowed_linker().instantiate_async(&mut store, &component))?;
        let run = instance.get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")?;
        drive(store.run_concurrent(async |a| {
            let mut call = pin!(run.call_concurrent(a, (value, ticket)));
            if pending {
                std::future::poll_fn(|cx| {
                    if let Poll::Ready(returned) = call.as_mut().poll(cx) {
                        return Poll::Ready(returned.and_then(|_| {
                            Err(wasmtime::Error::msg("scope finished before I/O release"))
                        }));
                    }
                    let mut t = trace.lock().unwrap();
                    if t.polled.contains(&ticket) {
                        Poll::Ready(Ok(()))
                    } else {
                        t.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                a.with(|mut s| s.as_context_mut().gc(None))?;
                let mut t = trace.lock().unwrap();
                wasmtime::ensure!(
                    t.starts[&ticket].0 == 2 && t.live.len() == 2 && t.canonical_drops.is_empty(),
                    "premature destruction"
                );
                t.released.insert(ticket);
                for wake in t.wakers.drain(..) {
                    wake.wake();
                }
            }
            call.await
        }))?
    })();
    drop(store);
    assert_eq!(result.expect("retired task scope"), (value,));
    let t = trace.lock().unwrap();
    let expected = if pending { vec![2, 1] } else { vec![1] };
    assert_eq!(t.canonical_drops, expected);
    assert_eq!(t.backing_drops, expected);
    assert_eq!(t.reads, if pending { vec![1] } else { vec![] });
    assert_eq!(t.starts.len(), usize::from(pending));
    assert!(t.live.is_empty());
    println!("{label} pending={pending} exact-canonical-drops={expected:?} post-exit-reads=0");
}

pub(super) fn save_inputs(label: &str, source: &str, wit: &str) {
    if let Some(dir) = std::env::var_os("SUSS_ASYNC_OWNED_ARTIFACT_DIR") {
        let out = std::path::Path::new(&dir);
        std::fs::create_dir_all(out).unwrap();
        std::fs::write(out.join(format!("{label}.sus")), source).unwrap();
        std::fs::write(out.join(format!("{label}.wit")), wit).unwrap();
    }
}
