//! Original static-member cancellation profiles derived from the adjacent owned
//! canonical callers. Change only selected export aliases; retain caller cores.
use super::async_owned_event6::{caller_with_template, member};
use super::*;

fn static_caller(template: &[u8], source: &[u8]) -> Vec<u8> {
    use wasm_encoder::{Alias, ComponentAliasSection, ComponentExportKind as K, RawSection};
    use wasmparser::{ComponentAlias, ComponentExternalKind as P, ExternalKind};
    let mut result = wasm_encoder::Component::new();
    let (mut depth, mut remapped) = (0, 0);
    let mut cores = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let payload = payload.unwrap();
        if depth == 0 {
            if let wasmparser::Payload::ComponentAliasSection(items) = &payload {
                let mut aliases = ComponentAliasSection::new();
                for item in items.clone() {
                    match item.unwrap() {
                        ComponentAlias::InstanceExport {
                            instance_index: 1,
                            kind: P::Func,
                            name,
                        } if name == "run" || name == "run-alt" => {
                            let (interface, index) = if name == "run" {
                                ("service", 2)
                            } else {
                                ("mirror", 3)
                            };
                            aliases.alias(Alias::InstanceExport {
                                instance: 1,
                                kind: K::Instance,
                                name: interface,
                            });
                            aliases.alias(Alias::InstanceExport {
                                instance: index,
                                kind: K::Func,
                                name: "[static]marker.run",
                            });
                            remapped += 1;
                        }
                        ComponentAlias::InstanceExport {
                            instance_index,
                            kind,
                            name,
                        } => {
                            let kind = match kind {
                                P::Func => K::Func,
                                P::Type => K::Type,
                                P::Instance => K::Instance,
                                _ => panic!("unexpected template component alias"),
                            };
                            aliases.alias(Alias::InstanceExport {
                                instance: instance_index,
                                kind,
                                name,
                            });
                        }
                        ComponentAlias::CoreInstanceExport {
                            instance_index,
                            kind,
                            name,
                        } => {
                            let kind = match kind {
                                ExternalKind::Func => wasm_encoder::ExportKind::Func,
                                ExternalKind::Memory => wasm_encoder::ExportKind::Memory,
                                _ => panic!("unexpected template core alias"),
                            };
                            aliases.alias(Alias::CoreInstanceExport {
                                instance: instance_index,
                                kind,
                                name,
                            });
                        }
                        _ => panic!("unexpected outer alias in canonical caller template"),
                    }
                }
                result.section(&aliases);
            } else if let Some((id, range)) = payload.as_section() {
                result.section(&RawSection {
                    id,
                    data: &template[range.start as usize..range.end as usize],
                });
            }
            if let wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } = &payload
            {
                cores.push(
                    template[unchecked_range.start as usize..unchecked_range.end as usize].to_vec(),
                );
            }
        }
        match payload {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(remapped, 2);
    let template = result.finish();
    let mut actual = Vec::new();
    depth = 0;
    for payload in wasmparser::Parser::new(0).parse_all(&template) {
        match payload.unwrap() {
            wasmparser::Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    actual.push(
                        template[unchecked_range.start as usize..unchecked_range.end as usize]
                            .to_vec(),
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    assert_eq!(
        actual, cores,
        "both actual caller cores byte-identical to checked canonical template"
    );
    assert_eq!(cores.len(), 2);
    println!("static-export-event6 template-alias-remaps=2 exact-unchanged-caller-cores=2");
    caller_with_template(&template, source)
}
mod pending {
    use super::*;
    const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def unclaimed (atom nil))
(def cleanup-mode 0) (def cleanup-entered false)
(defn unclaimed-status []
 (if (and (== cleanup-mode 2) (not cleanup-entered)) 0
  (if (nil? @unclaimed) 0 (suss.internal.async/status @unclaimed))))
(defn invoke [ticket mode offset]
 (let [value (if (== ticket 1) 18446744073709551615N 9223372036854775819N)
       request (host/relay (host/open value) ticket)
       blocker (host/consume (host/open (+ 30 ticket)) (+ 100 ticket) false)]
  (if (== ticket 1) (do (reset! unclaimed request) (set! cleanup-mode mode) (set! cleanup-entered false)) nil)
  (future
   (try
    (if (and (== ticket 1) (== mode 2)) (throw "enter cleanup before event6") nil)
    (await blocker)
    (let [returned (await request)]
     (try
      (if (== (host/read returned) value) nil (throw "owned value crossed invocations"))
      (+ offset ticket)
      (finally (suss.resource/close! returned))))
    (finally
     (if (and (== ticket 1) (> mode 0))
      (let [cleanup (host/relay (host/open value) 301)]
       (set! cleanup-entered true)
       (let [returned (await cleanup)]
        (try
         (if (== (host/read returned) value) nil (throw "owned cleanup payload changed"))
         (finally (suss.resource/close! returned))))) nil))))))
(defn run [ticket mode] (invoke ticket mode 100))
(defn run-alt [ticket mode] (invoke ticket mode 200))"#;

    fn compile() -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("app.sus");
        let wit = dir.path().join("api.wit");
        let schema = WIT[..WIT.find("world api").unwrap()].to_owned()
            + r#"interface public {
 use storage.{counter};
 resource marker { run:static async func(ticket:u32,mode:u32)->u32; }
}
world api {
 import storage;
 export unclaimed-status:func()->u32;
 export service:public; export mirror:public;
}"#;
        std::fs::write(&source, SOURCE).unwrap();
        std::fs::write(&wit, schema).unwrap();
        let options = AotOptions {
            exports: [
                ("service#[static]marker.run", "run"),
                ("mirror#[static]marker.run", "run-alt"),
                ("unclaimed-status", "unclaimed-status"),
            ]
            .into_iter()
            .map(|(path, source)| (path.into(), Symbol::namespaced("app", source)))
            .collect(),
            imports: [
                ("[constructor]counter", "open"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
            ]
            .into_iter()
            .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
            .collect(),
            async_imports: ["relay", "consume"]
                .into_iter()
                .map(|n| AsyncImportMapping {
                    wit_name: format!("{PROVIDER}#{n}"),
                    source: Symbol::namespaced("host", n),
                })
                .collect(),
            ..Default::default()
        };

        let mut resolve = wit_parser::Resolve::default();
        let (package, _) = resolve.push_path(&wit).unwrap();
        let world = resolve.select_world(&[package], Some("api")).unwrap();
        let mut actual = Vec::new();
        for (key, item) in &resolve.worlds[world].exports {
            if let wit_parser::WorldItem::Interface { id, .. } = item {
                for (name, function) in &resolve.interfaces[*id].functions {
                    assert!(matches!(
                        function.kind,
                        wit_parser::FunctionKind::AsyncStatic(_)
                    ));
                    actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
        }
        actual.sort();
        assert_eq!(
            actual,
            ["mirror#[static]marker.run", "service#[static]marker.run"]
        );
        println!("upstream-static-export-event6 paths={actual:?}");
        println!(
            "public-file-aot async-owned-event6 compiler-source-sha256={}",
            suss_compile::compiler_source_sha256()
        );
        compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
    }
    #[test]
    fn async_resource_static_exports_pending_canonical_cancel() {
        let original = compile();
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, suss) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-event6-pending-source-observed-{observe}"),
                &suss,
            );
            let bytes = static_caller(
                include_bytes!("../fixtures/canonical_owned_event6_export_pair.wasm"),
                &suss,
            );
            artifact(
                &format!("static-export-event6-pending-caller-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let mut names = component
                .component_type()
                .imports(engine())
                .map(|(n, _)| n.to_owned())
                .collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["ack", "cancel-requested", PROVIDER]);
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut linker = linker();
            let ack_trace = trace.clone();
            linker
            .root()
            .func_wrap("ack", move |_: StoreContextMut<'_, State>, (): ()| {
                let mut s = ack_trace.lock().unwrap();
                s.ack = true;
                let target = s.starts[&1].0;
                if s.live.contains_key(&target) {
                    return Err(wasmtime::Error::msg(format!(
                        "event6 ACK leaked Ready unclaimed owner id={target}; live ids={:?}",
                        s.live.keys().collect::<Vec<_>>()
                    )));
                }
                assert!(!s.live.contains_key(&s.starts[&101].0));
                let mut expected = vec![];
                if s.mode > 0 {
                    let cleanup = s.starts[&301].0;
                    if !s.reads.contains(&cleanup) {
                        return Err(wasmtime::Error::msg("event6 interrupted already-awaited owned cleanup before its payload was read"));
                    }
                    assert!(!s.live.contains_key(&cleanup));
                    expected.push(cleanup);
                }
                expected.push(target);
                assert_eq!(s.canonical_drops, expected);
                assert_eq!(
                    s.live.len(),
                    2,
                    "only sibling owned result and body operation remain live"
                );
                assert!(!s.returned.contains(&2) && !s.returned.contains(&102));
                assert!(!s.io_drops.contains(&2) && !s.io_drops.contains(&102));
                Ok(())
            })
            .unwrap();
            let request_trace = trace.clone();
            linker
                .root()
                .func_wrap(
                    "cancel-requested",
                    move |_: StoreContextMut<'_, State>, (): ()| {
                        let mut s = request_trace.lock().unwrap();
                        s.cancel_requested = true;
                        if s.mode == 2 {
                            assert!(
                                s.polled.contains(&301),
                                "cleanup must be natively pending before cancellation"
                            );
                            assert!(!s.returned.contains(&301));
                        }
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Ok(())
                    },
                )
                .unwrap();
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
            macro_rules! healthy {
            ($result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!("failed-static-event6-store-consumed backing={:?} io={:?} live={:?}", s.backing_drops, s.io_drops, s.live);
                        panic!("static event6 failure after Store retirement: {error:#}");
                    }
                }
            };
        }
            let instance = healthy!(drive(linker.instantiate_async(&mut store, &component)));
            let mut stats = Vec::new();
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let index = member(instance, &mut store, name);
                    stats.push(
                        instance
                            .get_typed_func::<(), (u64,)>(&mut store, index)
                            .unwrap(),
                    );
                }
            }
            let mut drivers = Vec::new();
            if observe {
                for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let index = member(instance, &mut store, name);
                    drivers.push(
                        instance
                            .get_typed_func::<(), (u32,)>(&mut store, index)
                            .unwrap(),
                    );
                }
            }
            for distinct in [false, true] {
                for mode in 0..3 {
                    *trace.lock().unwrap() = Trace {
                        mode,
                        ..Default::default()
                    };
                    store.set_fuel(100_000_000).unwrap();
                    let run = instance
                        .get_typed_func::<(u32,), (u32,)>(
                            &mut store,
                            if distinct {
                                "cancel-different"
                            } else {
                                "cancel-same"
                            },
                        )
                        .unwrap();
                    let execution = drive(store.run_concurrent(async |accessor| {
                        let mut call = pin!(run.call_concurrent(accessor, (mode,)));
                        std::future::poll_fn(|cx| {
                            match call.as_mut().poll(cx) {
                                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                                Poll::Ready(Ok(_)) => {
                                    panic!("caller finished before sibling release")
                                }
                                Poll::Pending => (),
                            }
                            let mut s = trace.lock().unwrap();
                            if [1, 2, 101, 102]
                                .iter()
                                .all(|ticket| s.polled.contains(ticket))
                            {
                                s.released.insert(1);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                            if s.cancel_requested && s.polled.contains(&301) {
                                s.released.insert(301);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                            if s.ack {
                                Poll::Ready(Ok(()))
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await?;
                        if observe {
                            assert_ne!(stats[0].call_concurrent(accessor, ()).await?.0, 0);
                            assert_eq!(
                                stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                                2
                            );
                            let leases = stats[2].call_concurrent(accessor, ()).await?.0;
                            assert_eq!(leases & 0xffff_ffff, 1);
                            assert!(leases >> 32 <= 3);
                            for (i, driver) in drivers.iter().enumerate() {
                                assert_eq!(
                                    driver.call_concurrent(accessor, ()).await?.0,
                                    u32::from(i == usize::from(distinct))
                                );
                            }
                        }
                        {
                            let mut s = trace.lock().unwrap();
                            assert!(s.ack);
                            s.released.insert(2);
                            s.released.insert(102);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        let answer = call.await?.0;
                        assert_eq!(answer, if distinct { 202 } else { 102 });
                        Ok::<(), wasmtime::Error>(())
                    }));
                    if let Err(error) = execution.and_then(|result| result) {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!(
                            "failed-event6-store-consumed-before-rust-trace ack={} starts={:?} returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}",
                            s.ack,
                            s.starts,
                            s.returned,
                            s.canonical_drops,
                            s.backing_drops,
                            s.io_drops,
                            s.live
                        );
                        panic!("owned event6 failed: {error:#}");
                    }
                    healthy!(store.gc(None));
                    assert!(store.data().table.is_empty());
                    let s = trace.lock().unwrap();
                    assert!(s.live.is_empty());
                    assert_eq!(s.backing_drops.len(), if mode == 0 { 4 } else { 5 });
                    assert_eq!(s.io_drops.len(), if mode == 0 { 4 } else { 5 });
                    let mut expected = vec![];
                    if mode > 0 {
                        expected.push(s.starts[&301].0);
                    }
                    expected.extend([s.starts[&1].0, s.starts[&2].0]);
                    assert_eq!(s.canonical_drops, expected);
                    drop(s);
                    if observe {
                        assert_eq!(healthy!(drive(stats[0].call_async(&mut store, ()))).0, 0);
                        for (i, f) in stats[1..].iter().enumerate() {
                            let count = healthy!(drive(f.call_async(&mut store, ()))).0;
                            assert_eq!(count & 0xffff_ffff, 0);
                            assert!(count >> 32 <= if i == 1 { 3 } else { 256 });
                        }
                    }
                    for driver in &drivers {
                        assert_eq!(healthy!(drive(driver.call_async(&mut store, ()))).0, 0);
                    }
                    assert!(store.data().peak_rep <= 3);
                    println!(
                        "static-export-event6-pending observed={observe} distinct={distinct} mode={mode} guest-ready-probe=true actual-cancel-ack=true target-retired-before-ack=true pending-sibling-isolated=true backing-drops={} io-drops={}",
                        if mode == 0 { 4 } else { 5 },
                        if mode == 0 { 4 } else { 5 }
                    );
                }
            }
        }
    }
}

mod ready {
    use super::*;
    const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def kept nil) (def target-root nil)
(defn root-status [] (if (nil? target-root) 0 (suss.internal.async/status target-root)))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn close-kept []
 (let [owner kept]
  (try [(host/identity owner) (host/read owner)]
   (finally (suss.resource/close! owner) (set! kept nil)))))
(defn invoke [owner ticket]
 (let [value (host/read owner) identity (host/identity owner)
       request (host/relay owner ticket)
       child (if (== ticket 1)
               (future
                (try (await (host/consume (host/open 31) 101 false))
                 (finally (await (host/consume (host/open 41) 401 false))))) nil)
       task (future
             (let [returned (await request)]
              (if (and (== value (host/read returned)) (== identity (host/identity returned))
                       (rejected (fn [] (host/read owner))))
               nil (throw "owned export changed identity/value or revived input alias"))
              (if (== ticket 1) (set! kept returned) nil)
              returned))]
  (if (== ticket 1) (set! target-root task) nil)
  task))
(defn run [owner ticket] (invoke owner ticket))
(defn run-alt [owner ticket] (invoke owner ticket))"#;

    fn compile() -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("app.sus");
        let wit = dir.path().join("api.wit");
        let schema = WIT[..WIT.find("world api").unwrap()].to_owned()
            + r#"interface public {
 use storage.{counter};
 resource marker { run:static async func(value:own<counter>,ticket:u32)->own<counter>; }
}
world api {
 import storage;
 export root-status:func()->u32; export close-kept:func()->tuple<u32,u64>;
 export service:public; export mirror:public;
}"#;
        std::fs::write(&source, SOURCE).unwrap();
        std::fs::write(&wit, schema).unwrap();
        let options = AotOptions {
            exports: [
                ("service#[static]marker.run", "run"),
                ("mirror#[static]marker.run", "run-alt"),
                ("root-status", "root-status"),
                ("close-kept", "close-kept"),
            ]
            .into_iter()
            .map(|(path, source)| (path.into(), Symbol::namespaced("app", source)))
            .collect(),
            imports: [
                ("[constructor]counter", "open"),
                ("[method]counter.read", "read"),
                ("[method]counter.identity", "identity"),
            ]
            .into_iter()
            .map(|(p, n)| (format!("{PROVIDER}#{p}"), Symbol::namespaced("host", n)))
            .collect(),
            async_imports: ["relay", "consume"]
                .into_iter()
                .map(|n| AsyncImportMapping {
                    wit_name: format!("{PROVIDER}#{n}"),
                    source: Symbol::namespaced("host", n),
                })
                .collect(),
            ..Default::default()
        };

        let mut resolve = wit_parser::Resolve::default();
        let (package, _) = resolve.push_path(&wit).unwrap();
        let world = resolve.select_world(&[package], Some("api")).unwrap();
        let mut actual = Vec::new();
        for (key, item) in &resolve.worlds[world].exports {
            if let wit_parser::WorldItem::Interface { id, .. } = item {
                for (name, function) in &resolve.interfaces[*id].functions {
                    assert!(matches!(
                        function.kind,
                        wit_parser::FunctionKind::AsyncStatic(_)
                    ));
                    actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
        }
        actual.sort();
        assert_eq!(
            actual,
            ["mirror#[static]marker.run", "service#[static]marker.run"]
        );
        println!("upstream-static-export-event6 paths={actual:?}");
        println!(
            "public-file-aot owned-export-ready-cancel compiler-source-sha256={}",
            suss_compile::compiler_source_sha256()
        );
        compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
    }
    #[test]
    fn async_resource_static_exports_ready_canonical_cancel() {
        let original = compile();
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, suss) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-event6-ready-source-observed-{observe}"),
                &suss,
            );
            let bytes = static_caller(
                include_bytes!("../fixtures/canonical_owned_export_ready_cancel.wasm"),
                &suss,
            );
            artifact(
                &format!("static-export-event6-ready-caller-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut linker = linker();
            let ack_trace = trace.clone();
            linker
            .root()
            .func_wrap("ack", move |_: StoreContextMut<'_, State>, (): ()| {
                let mut s = ack_trace.lock().unwrap();
                s.ack = true;
                let target = s.starts[&1].0;
                let sibling = s.starts[&2].0;
                if s.live.keys().copied().collect::<Vec<_>>() != [target, sibling] {
                    return Err(wasmtime::Error::msg(
                        "cancelled Ready result lost source ownership or cleanup did not retire",
                    ));
                }
                assert!(
                    s.canonical_drops.is_empty(),
                    "neither owned result has been disposed or exported before A ACK"
                );
                assert!(s.cancel_requested && s.returned.contains(&1) && s.returned.contains(&401));
                assert!(!s.returned.contains(&2) && !s.returned.contains(&101));
                assert!(!s.io_drops.contains(&2));
                assert_eq!(
                    s.reads.iter().filter(|id| **id == target).count(),
                    2,
                    "source read before move and after returned lift"
                );
                Ok(())
            })
            .unwrap();
            let request_trace = trace.clone();
            linker
                .root()
                .func_wrap(
                    "cancel-requested",
                    move |_: StoreContextMut<'_, State>, (): ()| {
                        let mut s = request_trace.lock().unwrap();
                        s.cancel_requested = true;
                        assert!(!s.returned.contains(&401));
                        for w in s.wakers.drain(..) {
                            w.wake();
                        }
                        Ok(())
                    },
                )
                .unwrap();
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
            macro_rules! healthy {
            ($result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(error) => {
                        drop(store);
                        let s = trace.lock().unwrap();
                        eprintln!("failed-static-event6-store-consumed backing={:?} io={:?} live={:?}", s.backing_drops, s.io_drops, s.live);
                        panic!("static event6 failure after Store retirement: {error:#}");
                    }
                }
            };
        }
            let instance = healthy!(drive(linker.instantiate_async(&mut store, &component)));
            let i = member(instance, &mut store, "close-kept");
            let close = instance
                .get_typed_func::<(), ((u32, u64),)>(&mut store, i)
                .unwrap();
            let i = member(instance, &mut store, "root-status");
            let status = instance
                .get_typed_func::<(), (u32,)>(&mut store, i)
                .unwrap();
            let mut stats = Vec::new();
            let mut drivers = Vec::new();
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let i = member(instance, &mut store, name);
                    stats.push(
                        instance
                            .get_typed_func::<(), (u64,)>(&mut store, i)
                            .unwrap(),
                    );
                }
                for name in ["async-retirement-stats", "async-retirement-stats-1"] {
                    let i = member(instance, &mut store, name);
                    drivers.push(
                        instance
                            .get_typed_func::<(), (u32,)>(&mut store, i)
                            .unwrap(),
                    );
                }
            }
            let scopes = std::env::var("SUSS_ASYNC_STATIC_EXPORT_READY_CANCEL_SCOPES")
                .map_or(16, |value| value.parse::<u32>().unwrap());
            assert!(scopes >= 16);
            for distinct in [false, true] {
                for scope in 0..scopes {
                    *trace.lock().unwrap() = Trace::default();
                    store.set_fuel(100_000_000).unwrap();
                    let run = instance
                        .get_typed_func::<(u32,), (Resource<HostCounter>,)>(
                            &mut store,
                            if distinct {
                                "cancel-different"
                            } else {
                                "cancel-same"
                            },
                        )
                        .unwrap();
                    let execution = drive(store.run_concurrent(async |accessor| {
                        let mut call = pin!(run.call_concurrent(accessor, (scope,)));
                        std::future::poll_fn(|cx| {
                            match call.as_mut().poll(cx) {
                                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                                Poll::Ready(Ok(_)) => {
                                    return Poll::Ready(Err(wasmtime::Error::msg(
                                        "owned caller returned before sibling release",
                                    )));
                                }
                                Poll::Pending => (),
                            }
                            let mut s = trace.lock().unwrap();
                            if [1, 2, 101].iter().all(|t| s.polled.contains(t)) {
                                s.released.insert(1);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                            if s.cancel_requested && s.polled.contains(&401) {
                                s.released.insert(401);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                            if s.ack {
                                Poll::Ready(Ok(()))
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await?;
                        assert_eq!(
                            status.call_concurrent(accessor, ()).await?.0,
                            1,
                            "canonical cancellation preserves Ready first outcome"
                        );
                        if observe {
                            assert_ne!(stats[0].call_concurrent(accessor, ()).await?.0, 0);
                            assert_eq!(
                                stats[1].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                                1
                            );
                            assert_eq!(
                                stats[2].call_concurrent(accessor, ()).await?.0 & 0xffff_ffff,
                                1
                            );
                            for (i, f) in drivers.iter().enumerate() {
                                assert_eq!(
                                    f.call_concurrent(accessor, ()).await?.0,
                                    u32::from(i == usize::from(distinct))
                                );
                            }
                        }
                        let (target, target_value) = {
                            let s = trace.lock().unwrap();
                            (s.starts[&1].0, s.starts[&1].1)
                        };
                        assert_eq!(
                            close.call_concurrent(accessor, ()).await?.0,
                            (target, target_value)
                        );
                        {
                            let mut s = trace.lock().unwrap();
                            let sibling = s.starts[&2].0;
                            assert_eq!(s.live.keys().copied().collect::<Vec<_>>(), [sibling]);
                            assert_eq!(s.canonical_drops, [target]);
                            assert!(!s.returned.contains(&2));
                            s.released.insert(2);
                            for w in s.wakers.drain(..) {
                                w.wake();
                            }
                        }
                        let owner = call.await?.0;
                        assert!(owner.owned());
                        Ok::<_, wasmtime::Error>(owner)
                    }));
                    let returned = match execution.and_then(|result| result) {
                        Ok(owner) => owner,
                        Err(error) => {
                            drop(store);
                            let s = trace.lock().unwrap();
                            eprintln!(
                                "failed-owned-export-store-consumed ack={} starts={:?} returned={:?} canonical-drops={:?} backing-drops={:?} io-drops={:?} live={:?}",
                                s.ack,
                                s.starts,
                                s.returned,
                                s.canonical_drops,
                                s.backing_drops,
                                s.io_drops,
                                s.live
                            );
                            panic!("owned Ready cancellation failed: {error:#}");
                        }
                    };
                    let owner = store.data_mut().table.delete(returned).unwrap();
                    {
                        let s = trace.lock().unwrap();
                        assert_eq!(
                            (owner.id, owner.value, (&*owner as *const Counter) as usize),
                            s.starts[&2]
                        );
                        assert_eq!(s.canonical_drops, [s.starts[&1].0]);
                    }
                    drop(owner);
                    healthy!(store.gc(None));
                    assert!(store.data().table.is_empty());
                    {
                        let s = trace.lock().unwrap();
                        assert!(s.live.is_empty());
                        assert_eq!(s.backing_drops.len(), 4);
                        assert_eq!(s.io_drops.len(), 4);
                    }
                    if observe {
                        assert_eq!(healthy!(drive(stats[0].call_async(&mut store, ()))).0, 0);
                        for (i, f) in stats[1..].iter().enumerate() {
                            let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                            assert_eq!(n & 0xffff_ffff, 0);
                            assert!(n >> 32 <= if i == 1 { 2 } else { 256 });
                        }
                        for f in &drivers {
                            assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                        }
                    }
                    assert!(store.data().peak_rep <= 3);
                    println!(
                        "static-export-event6-ready observed={observe} distinct={distinct} scope={scope} real-ready-root=true source-owner-retained-before-handoff=true explicit-source-close=1 typed-caller-owner-dispose=1 backing-drops=4 io-drops=4 source-canonical-drops=1"
                    );
                }
            }
        }
    }
}
