//! Owned-source handles lent to pending imported resource methods.
use super::*;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [value ticket]
 (future
  (let [owner (host/open value)]
   (try
    (let [request (host/read-async owner ticket)]
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "pending borrow allowed owner close"))
     (when-not (rejected (fn [] (host/consume owner 900 false))) (throw "pending borrow allowed owner move"))
     (let [answer (await request)]
      (if (== answer (host/read owner)) answer (throw "pending borrowed value changed"))))
    (finally (suss.resource/close! owner))))))"#;
fn compile_borrowed(source_text: &str) -> Vec<u8> {
    compile_borrowed_with_cancel(source_text, false)
}
fn compile_borrowed_with_cancel(source_text: &str, cancellation: bool) -> Vec<u8> {
    compile_case(source_text, cancellation, None)
}
fn compile_case(source_text: &str, cancellation: bool, label: Option<&str>) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = WIT[..WIT.find("world api").unwrap()].replace(
        "identity:func()->u32;}",
        "identity:func()->u32;read-async:async func(ticket:u32)->u64;}",
    ) + "world api { import storage; export run:async func(value:u64,ticket:u32)->u64; }";
    let schema = if cancellation {
        schema.replace(
            "export run:",
            "export cancel-first:func()->tuple<bool,u32,u32>; export verify-protected:func()->bool; export run:",
        )
    } else {
        schema
    };
    let mut exports = vec![("run".into(), Symbol::namespaced("app", "run"))];
    if cancellation {
        exports.push((
            "cancel-first".into(),
            Symbol::namespaced("app", "cancel-first"),
        ));
        exports.push((
            "verify-protected".into(),
            Symbol::namespaced("app", "verify-protected"),
        ));
    }
    std::fs::write(&source, source_text).unwrap();
    std::fs::write(&wit, &schema).unwrap();
    let options = AotOptions {
        exports,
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
        async_imports: [
            ("relay", "relay"),
            ("consume", "consume"),
            ("[method]counter.read-async", "read-async"),
        ]
        .into_iter()
        .map(|(path, name)| AsyncImportMapping {
            wit_name: format!("{PROVIDER}#{path}"),
            source: Symbol::namespaced("host", name),
        })
        .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    let mut actual = vec![];
    let mut methods = 0;
    for (key, item) in &resolve.worlds[world].imports {
        let wit_parser::WorldItem::Interface { id, .. } = item else {
            panic!("unexpected import")
        };
        for (name, function) in &resolve.interfaces[*id].functions {
            actual.push(format!("{}#{name}", resolve.name_world_key(key)));
            if let wit_parser::FunctionKind::AsyncMethod(resource) = function.kind {
                let wit_parser::Type::Id(receiver) = function.params[0].ty else {
                    panic!("method self is not a handle")
                };
                assert!(
                    matches!(resolve.types[receiver].kind, wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(id)) if id == resource)
                );
                methods += 1;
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
        "public-file-aot borrowed-import-method upstream-AsyncMethod=1 complete-paths={actual:?} compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    if let Some(label) = label {
        if let Some(dir) = std::env::var_os("SUSS_ASYNC_OWNED_ARTIFACT_DIR") {
            let out = std::path::Path::new(&dir);
            std::fs::create_dir_all(out).unwrap();
            std::fs::write(out.join(format!("{label}.sus")), source_text).unwrap();
            std::fs::write(out.join(format!("{label}.wit")), schema).unwrap();
        }
    }
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
struct BorrowedIo {
    trace: Arc<Mutex<Trace>>,
    ticket: u32,
    id: u32,
    healthy_return: bool,
}
impl Drop for BorrowedIo {
    fn drop(&mut self) {
        let mut s = self
            .trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.healthy_return {
            assert!(
                s.live.contains_key(&self.id),
                "owner physically disposed before borrowed I/O ended"
            );
        }
        s.io_drops.push(self.ticket);
    }
}
fn borrowed_linker() -> Linker<State> {
    let mut linker = linker();
    linker
        .instance(PROVIDER)
        .unwrap()
        .func_wrap_concurrent(
            "[method]counter.read-async",
            |accessor, (owner, ticket): (Resource<HostCounter>, u32)| {
                assert!(!owner.owned(), "actual canonical receiver must be borrowed");
                let physical = accessor.with(|mut access| {
                    let owner = access.get().table.get(&owner)?;
                    Ok::<_, wasmtime::Error>((
                        owner.id,
                        owner.value,
                        (&**owner as *const Counter) as usize,
                    ))
                });
                Box::pin(async move {
                    let physical = physical?;
                    let trace = accessor.with(|mut access| access.get().trace.clone());
                    trace.lock().unwrap().starts.insert(ticket, physical);
                    let mut io = BorrowedIo {
                        trace: trace.clone(),
                        ticket,
                        id: physical.0,
                        healthy_return: false,
                    };
                    std::future::poll_fn(|cx| {
                        let alive = accessor.with(|mut access| {
                            let owner = access.get().table.get(&owner)?;
                            Ok::<_, wasmtime::Error>((
                                owner.id,
                                owner.value,
                                (&**owner as *const Counter) as usize,
                            ))
                        });
                        match alive {
                            Err(error) => return Poll::Ready(Err(error)),
                            Ok(actual) => assert_eq!(actual, physical),
                        }
                        let mut s = trace.lock().unwrap();
                        s.polled.insert(ticket);
                        if s.released.contains(&ticket) {
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    io.healthy_return = true;
                    trace.lock().unwrap().returned.push(ticket);
                    drop(io);
                    Ok((physical.1,))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn pending_imported_method_pins_owner_and_rejects_close_and_move() {
    let original = compile_borrowed(SOURCE);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("async-borrowed-method-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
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
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy{($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-borrowed-store-consumed starts={:?} backing={:?} io={:?} live={:?}",s.starts,s.backing_drops,s.io_drops,s.live);panic!("borrowed method failed after Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(
            borrowed_linker().instantiate_async(&mut store, &component)
        ));
        let run = instance
            .get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")
            .unwrap();
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let ticket = 10;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (value, ticket)));
                std::future::poll_fn(|cx| {
                    match call.as_mut().poll(cx) {
                        Poll::Ready(result) => {
                            return Poll::Ready(Err(match result {
                                Err(error) => error,
                                Ok(_) => wasmtime::Error::msg(
                                    "borrowed method finished before native release",
                                ),
                            }));
                        }
                        Poll::Pending => (),
                    }
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&ticket) {
                        assert_eq!(s.live.len(), 1);
                        assert!(s.backing_drops.is_empty());
                        Poll::Ready(Ok(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                {
                    let mut s = trace.lock().unwrap();
                    s.released.insert(ticket);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                call.await
            }))
            .and_then(|r| r);
            assert_eq!(healthy!(result).0, value);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let id = s.starts[&ticket].0;
                assert_eq!(s.starts.len(), 1);
                assert_eq!(s.backing_drops, [id]);
                assert_eq!(s.canonical_drops, [id]);
                assert_eq!(s.io_drops, [ticket]);
                assert!(s.live.is_empty());
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 384),
                    ("owned-result-stats", 1),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    if name == "canonical-stats" {
                        assert_eq!(n, 0);
                    } else {
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= bound);
                    }
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
            }
            assert!(store.data().peak_rep <= 0);
        }
        println!(
            "async-borrowed-method observed={observe} scopes={scopes} borrowed-self-real=true close-and-move-rejected-before-native=true physical-owner-live-until-I/O-end=true backing-drops={scopes} operation-drops={scopes} checked-Pending-GC={scopes} checked-return-GC={scopes} live=0 native-slots<=1"
        );
    }
}

const OVERLAPPING_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn protected [owner]
 (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "overlap allowed close"))
 (when-not (rejected (fn [] (host/consume owner 900 false))) (throw "overlap allowed move")))
(defn run [value order]
 (future
  (let [owner (host/open value)]
   (try
    (let [one (host/read-async owner 10) two (host/read-async owner 11)
          first (if (== order 0) one two) last (if (== order 0) two one)]
     (let [abandoned (suss.resource/await-borrows owner)]
      (when-not (suss.async/cancel! abandoned) (throw "waiter was not Pending")))
     (let [settled (suss.resource/await-borrows owner)]
      (when-not (suss.async/resolve! settled nil) (throw "fresh waiter was not Pending"))
      (protected owner))
     (let [wait-one (suss.resource/await-borrows owner)
           wait-two (suss.resource/await-borrows owner)]
     (when-not (and (== (suss.internal.async/status wait-one) 0) (== (suss.internal.async/status wait-two) 0))
      (throw "replacement waiters were not Pending"))
     (protected owner)
     (let [answer (await first)]
      (when-not (and (== (suss.internal.async/status wait-one) 0) (== (suss.internal.async/status wait-two) 0))
       (throw "first retirement resolved the shared owner waiters early"))
      (protected owner)
      (when-not (== answer (host/read owner)) (throw "first borrow changed"))
      (let [other (await last)]
       (when-not (and (nil? (await wait-one)) (nil? (await wait-two))
                     (nil? (await (suss.resource/await-borrows owner))))
        (throw "loan retirement must yield nil"))
       (if (== other (host/read owner)) other (throw "second borrow changed"))))))
    (finally (suss.resource/close! owner))))))"#;

#[test]
fn overlapping_imported_method_loans_retire_individually_in_both_orders() {
    let original = compile_borrowed(OVERLAPPING_SOURCE);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-borrowed-overlap-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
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
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy { ($r:expr) => { match $r {
            Ok(v) => v,
            Err(error) => {
                drop(store);
                let s = trace.lock().unwrap();
                eprintln!("failed-overlap-store-consumed starts={:?} backing={:?} io={:?} live={:?}", s.starts, s.backing_drops, s.io_drops, s.live);
                panic!("overlapping method failed after Store retirement: {error:#}");
            }
        } }; }
        let instance = healthy!(drive(
            borrowed_linker().instantiate_async(&mut store, &component)
        ));
        let run = instance
            .get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")
            .unwrap();
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let order = (scope % 2) as u32;
            let first = 10 + order;
            let last = 11 - order;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (value, order)));
                for stage in 0..2 {
                    std::future::poll_fn(|cx| {
                        if let Poll::Ready(result) = call.as_mut().poll(cx) {
                            return Poll::Ready(Err(result.err().unwrap_or_else(|| {
                                wasmtime::Error::msg(
                                    "overlapping call completed before final native release",
                                )
                            })));
                        }
                        let mut s = trace.lock().unwrap();
                        let reached = if stage == 0 {
                            s.polled.contains(&10) && s.polled.contains(&11)
                        } else {
                            s.reads.len() == 1
                        };
                        if reached {
                            assert_eq!(s.live.len(), 1);
                            assert!(s.backing_drops.is_empty());
                            assert_eq!(s.starts[&10], s.starts[&11]);
                            if stage == 0 {
                                assert!(s.io_drops.is_empty());
                                assert!(s.returned.is_empty());
                            } else {
                                assert_eq!(s.io_drops, [first]);
                                assert_eq!(s.returned, [first]);
                                assert!(!s.released.contains(&last));
                            }
                            Poll::Ready(Ok(()))
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await?;
                    accessor.with(|mut access| access.as_context_mut().gc(None))?;
                    let mut s = trace.lock().unwrap();
                    s.released.insert(if stage == 0 { first } else { last });
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                call.await
            }))
            .and_then(|r| r);
            assert_eq!(healthy!(result).0, value);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let id = s.starts[&10].0;
                assert_eq!(s.starts.len(), 2);
                assert_eq!(s.reads, [id, id]);
                assert_eq!(s.backing_drops, [id]);
                assert_eq!(s.canonical_drops, [id]);
                assert_eq!(s.returned, [first, last]);
                assert_eq!(s.io_drops, [first, last]);
                assert!(s.live.is_empty());
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 384),
                    ("owned-result-stats", 1),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    assert_eq!(n & 0xffff_ffff, 0);
                    assert!(n >> 32 <= bound);
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
            }
            assert_eq!(store.data().peak_rep, 0);
        }
        println!(
            "async-borrowed-overlap observed={observe} scopes={scopes} orders=both same-physical-owner=true individually-retired=true close-move-protected-before-and-between=true checked-Pending-GC={} checked-return-GC={scopes} backing-drops={scopes} io-drops={} native-slots<=1",
            2 * scopes,
            2 * scopes
        );
    }
}

const GUARDED_SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn run [value ticket]
 (future
  (doseq [bad [nil false 0 9007199254740993 "owner" {} []]]
   (when-not (rejected (fn [] (suss.resource/await-borrows bad)))
    (throw "retirement waiter accepted non-owner")))
  (suss.resource/call-with-scope
   (fn []
    (let [scoped (host/open value)]
     (when-not (rejected (fn [] (host/read-async scoped ticket)))
      (throw "pending borrow escaped synchronous scope"))
     (when-not (rejected (fn [] (suss.resource/await-borrows scoped)))
      (throw "retirement waiter extended synchronous scope"))
     (when-not (== (host/read scoped) value) (throw "scope rejection invalidated owner")))))
  (let [owner (host/open value)]
   (try
    (doseq [bad [-1 4294967296 "invalid-ticket" [ticket]]]
     (when-not (rejected (fn [] (host/read-async owner bad)))
      (throw "invalid later argument reached provider"))
     (when-not (== (host/read owner) value) (throw "later rejection invalidated owner")))
    (let [request (host/read-async owner ticket)]
     (when-not (rejected (fn [] (suss.resource/close! owner))) (throw "pending borrow allowed owner close"))
     (when-not (rejected (fn [] (host/consume owner 900 false))) (throw "pending borrow allowed owner move"))
     (let [answer (await request)]
      (if (== answer (host/read owner)) answer (throw "pending borrowed value changed"))))
    (finally
     (suss.resource/close! owner)
     (when-not (rejected (fn [] (suss.resource/await-borrows owner)))
      (throw "retirement waiter accepted closed owner")))))))
"#;

#[test]
fn invalid_later_arguments_and_synchronous_scoped_owners_reject_before_borrow_entry() {
    let original = compile_borrowed(GUARDED_SOURCE);
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    let scopes =
        std::env::var("SUSS_ASYNC_BORROWED_SCOPES").map_or(10_000usize, |s| s.parse().unwrap());
    assert!(scopes >= 16);
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("async-borrowed-guarded-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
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
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy{($r:expr)=>{match $r{Ok(v)=>v,Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-borrowed-store-consumed starts={:?} backing={:?} io={:?} live={:?}",s.starts,s.backing_drops,s.io_drops,s.live);panic!("borrowed method failed after Store retirement: {error:#}");}}};}
        let instance = healthy!(drive(
            borrowed_linker().instantiate_async(&mut store, &component)
        ));
        let run = instance
            .get_typed_func::<(u64, u32), (u64,)>(&mut store, "run")
            .unwrap();
        for scope in 0..scopes {
            *trace.lock().unwrap() = Trace::default();
            store.set_fuel(100_000_000).unwrap();
            let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let ticket = 10;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (value, ticket)));
                std::future::poll_fn(|cx| {
                    match call.as_mut().poll(cx) {
                        Poll::Ready(result) => {
                            return Poll::Ready(Err(match result {
                                Err(error) => error,
                                Ok(_) => wasmtime::Error::msg(
                                    "borrowed method finished before native release",
                                ),
                            }));
                        }
                        Poll::Pending => (),
                    }
                    let mut s = trace.lock().unwrap();
                    if s.polled.contains(&ticket) {
                        assert_eq!(s.live.len(), 1);
                        assert_eq!(s.backing_drops.len(), 1);
                        assert_eq!(s.canonical_drops, s.backing_drops);
                        Poll::Ready(Ok(()))
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await?;
                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                {
                    let mut s = trace.lock().unwrap();
                    s.released.insert(ticket);
                    for w in s.wakers.drain(..) {
                        w.wake();
                    }
                }
                call.await
            }))
            .and_then(|r| r);
            assert_eq!(healthy!(result).0, value);
            healthy!(store.gc(None));
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let id = s.starts[&ticket].0;
                assert_eq!(s.starts.len(), 1);
                assert_eq!(s.backing_drops.len(), 2);
                assert_eq!(s.backing_drops[1], id);
                assert_ne!(s.backing_drops[0], id);
                assert_eq!(s.canonical_drops, s.backing_drops);
                assert_eq!(s.reads.len(), 6);
                assert_eq!(s.io_drops, [ticket]);
                assert!(s.live.is_empty());
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 384),
                    ("owned-result-stats", 1),
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                    if name == "canonical-stats" {
                        assert_eq!(n, 0);
                    } else {
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= bound);
                    }
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
            }
            assert!(store.data().peak_rep <= 0);
        }
        println!(
            "async-borrowed-guarded observed={observe} scopes={scopes} borrowed-self-real=true close-and-move-rejected-before-native=true physical-owner-live-until-I/O-end=true backing-drops={} scoped-rejections={scopes} late-rejections={} operation-drops={scopes} checked-Pending-GC={scopes} checked-return-GC={scopes} live=0 native-slots<=1",
            2 * scopes,
            4 * scopes
        );
    }
}

#[path = "async_borrowed_nested.rs"]
mod nested;

#[path = "async_borrowed_cancel.rs"]
mod source_cancel;

#[path = "async_borrowed_event6.rs"]
mod event6;

#[path = "async_borrowed_arguments.rs"]
mod arguments;

#[path = "async_borrowed_nominal.rs"]
mod nominal;

#[path = "async_borrowed_faults.rs"]
mod faults;

#[path = "async_borrowed_owned_results.rs"]
mod owned_results;

#[path = "async_borrowed_generated.rs"]
mod generated;

// Reuse the actual nominal native provider for incoming async call-scope tests.
pub(super) fn incoming_argument_linker() -> Linker<State> {
    nominal::linker()
}

// Same real native mixed provider, with explicit fault selectors for incoming views.
pub(super) fn incoming_fault_linker(fault: Option<&'static str>) -> Linker<State> {
    arguments::linker_with_fault(true, fault)
}

#[path = "async_task_scopes.rs"]
mod task_scopes;
