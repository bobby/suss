//! Resource cancellation uses the canonical caller protocol and native gate
//! assertions from export_cancellation.rs. The original fixture is unchanged.
//! The independent Rust provider supplies actual resources/destructor counters.
use super::{artifact, async_ownership_stats, canonical_stats, drive, engine};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    AsContextMut, Store,
    component::{Component, Instance, Linker, Val},
};
const PROVIDER: &str = "fixture:rust-resources/provider@0.1.0";
const WORLD: &str = r#"world api {
 import provider;
 import work:async func(ticket:u32,mode:u32,label:string)->string;
 import cleanup:async func(ticket:u32,mode:u32,label:string)->string;
 import done:func(ticket:u32);
 export run:async func(ticket:u32,mode:u32)->u32;
 export run-alt:async func(ticket:u32,mode:u32)->u32;
}"#;
const SOURCE: &str = r#"(ns app (:require [host] [sync] [rust.host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0) (def marker (do (set! initialized (+ initialized 1)) initialized))
(def ^:dynamic *ticket* 0)
(defn invoke-pair [ticket mode offset]
 (future (binding [*ticket* ticket]
  (if (== marker 1) nil (throw "initialization replay"))
  (let [owner (rust.host/open (+ ticket (* mode 10)))
        label (str "request-λ𝄞-" ticket "-" mode)]
   (try
    (let [reply (await (host/work ticket mode label))]
     (if (= reply (str label "|reply")) nil (throw "body payload crossed"))
     (if (== *ticket* ticket) nil (throw "body binding crossed"))
     (+ offset ticket))
    (finally
     (let [reply (await (host/cleanup ticket mode (str label "|finally")))]
      (if (= reply (str label "|finally|reply")) nil (throw "cleanup payload crossed"))
      (if (== *ticket* ticket) nil (throw "cleanup binding crossed"))
      (if (== (rust.host/read owner) (+ ticket (* mode 10))) nil (throw "resource identity crossed"))
      (suss.resource/close! owner)
      (sync/done ticket))))))))
(defn run [ticket mode] (invoke-pair ticket mode 100))
(defn run-alt [ticket mode] (invoke-pair ticket mode 200))"#;

fn caller(template: &[u8], rust: &[u8], suss: &[u8]) -> Vec<u8> {
    use wasm_encoder::*;
    let mut result = Component::new();
    let (mut depth, mut inserted) = (0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(template) {
        let p = payload.unwrap();
        if depth == 0 {
            if let Some((id, range)) = p.as_section() {
                if id == u8::from(ComponentSectionId::Component) {
                    assert!(inserted < 2);
                    result.section(&RawSection {
                        id,
                        data: if inserted == 0 { rust } else { suss },
                    });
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
        match p {
            wasmparser::Payload::ModuleSection { .. }
            | wasmparser::Payload::ComponentSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert_eq!(inserted, 2);
    let bytes = result.finish();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    let (mut depth, mut nested) = (0, Vec::new());
    for p in wasmparser::Parser::new(0).parse_all(&bytes) {
        match p.unwrap() {
            wasmparser::Payload::ComponentSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    nested.push(
                        &bytes[usize::try_from(unchecked_range.start).unwrap()
                            ..usize::try_from(unchecked_range.end).unwrap()],
                    );
                }
                depth += 1;
            }
            wasmparser::Payload::ModuleSection { .. } => depth += 1,
            wasmparser::Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    assert_eq!(nested, [rust, suss]);
    bytes
}
#[derive(Default)]
struct Trace {
    mode: u32,
    starts: Vec<(&'static str, u32)>,
    polled: Vec<(&'static str, u32)>,
    returned: Vec<(&'static str, u32)>,
    drops: Vec<(&'static str, u32)>,
    done: Vec<u32>,
    ready: bool,
    ack: bool,
    released: bool,
    wakers: Vec<Waker>,
}
impl Trace {
    fn wake(&mut self) {
        for w in self.wakers.drain(..) {
            w.wake();
        }
    }
}
struct Operation(&'static str, u32, Arc<Mutex<Trace>>);
impl Drop for Operation {
    fn drop(&mut self) {
        let mut s = self.2.lock().unwrap();
        s.drops.push((self.0, self.1));
        s.wake();
    }
}
fn member(
    instance: Instance,
    store: &mut Store<()>,
    parent: &str,
    name: &str,
) -> wasmtime::component::ComponentExportIndex {
    let view = instance
        .get_export_index(&mut *store, None, parent)
        .unwrap();
    instance
        .get_export_index(&mut *store, Some(&view), name)
        .unwrap()
}
fn assert_stats(values: &[Val], expected: [u32; 4]) {
    let [Val::Record(fields)] = values else {
        panic!("independent Rust counter record")
    };
    let mut fields = fields
        .clone()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    for (name, n) in ["calls", "opened", "dropped", "live"]
        .into_iter()
        .zip(expected)
    {
        let Some(Val::U32(actual)) = fields.remove(name) else {
            panic!("Rust u32 counter {name}")
        };
        assert_eq!(actual, n, "{name}");
    }
    let Val::List(order) = fields.remove("drop-order").unwrap() else {
        panic!("Rust drop order")
    };
    let order = order
        .into_iter()
        .map(|value| {
            let Val::U32(value) = value else {
                panic!("Rust drop identity")
            };
            value
        })
        .collect::<Vec<_>>();
    assert_eq!(order, (1..=expected[2]).collect::<Vec<_>>());
    assert!(fields.is_empty());
}
fn resource_options(source_child: bool) -> AotOptions {
    let resource_mappings = [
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
    let mut imports = vec![("done".into(), Symbol::namespaced("sync", "done"))];
    imports.extend(resource_mappings.into_iter().map(|(path, name)| {
        (
            format!("{PROVIDER}#{path}"),
            Symbol::namespaced("rust.host", name),
        )
    }));
    let mut options = AotOptions {
        exports: ["run", "run-alt"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        imports,
        async_imports: ["work", "cleanup"]
            .into_iter()
            .map(|n| AsyncImportMapping {
                wit_name: n.into(),
                source: Symbol::namespaced("host", n),
            })
            .collect(),
        ..Default::default()
    };
    if source_child {
        options
            .imports
            .push(("latch".into(), Symbol::namespaced("sync", "latch")));
        options.async_imports.push(AsyncImportMapping {
            wit_name: "control".into(),
            source: Symbol::namespaced("host", "control"),
        });
    }
    options
}
fn prepare(text: &str, world: &str, source_child: bool) -> (Vec<u8>, Vec<u8>) {
    let (fixture, rust) = super::mixed_resource_rust::provider();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let schema = std::fs::read_to_string(fixture.join("api.wit")).unwrap() + "\n" + world;
    std::fs::write(&source, text).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let original = compile_file_with_options(
        &source,
        &wit,
        Some("api"),
        &[],
        &resource_options(source_child),
    )
    .unwrap();
    (original, rust)
}
#[test]
fn canonical_event6_releases_only_the_cancelled_resource_owner_after_awaited_cleanup() {
    let (original, rust) = prepare(SOURCE, WORLD, false);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    for (observe, suss) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-cancel-observed"
            } else {
                "mixed-resource-cancel-original"
            },
            &suss,
        );
        let bytes = caller(
            include_bytes!("../fixtures/canonical_resource_event6_export_pair.wasm"),
            &rust,
            &suss,
        );
        artifact(
            if observe {
                "mixed-resource-cancel-caller-observed"
            } else {
                "mixed-resource-cancel-caller-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["ack", "cleanup", "done", "ready", "work"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let linker = native_linker(trace.clone(), false);
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let rust_view = instance
            .get_export_index(&mut store, None, "rust-view")
            .unwrap();
        let provider = instance
            .get_export_index(&mut store, Some(&rust_view), PROVIDER)
            .unwrap();
        let stats_index = instance
            .get_export_index(&mut store, Some(&provider), "statistics")
            .unwrap();
        let stats = instance.get_func(&mut store, stats_index).unwrap();
        let mut values = [Val::Bool(false)];
        drive(stats.call_async(&mut store, &[], &mut values)).unwrap();
        assert_stats(&values, [0, 0, 0, 0]);
        let memory = observe.then(|| {
            let i = member(instance, &mut store, "source-view", "canonical-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let operations = observe.then(|| {
            let i = member(instance, &mut store, "source-view", "async-ownership-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let drivers = if observe {
            ["async-retirement-stats", "async-retirement-stats-1"]
                .into_iter()
                .map(|n| {
                    let i = member(instance, &mut store, "source-view", n);
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let mut completed = 0;
        for distinct in [false, true] {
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
            for mode in [0, 1] {
                *trace.lock().unwrap() = Trace {
                    mode,
                    ..Default::default()
                };
                store.set_fuel(100_000_000).unwrap();
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut pending = pin!(run.call_concurrent(accessor, (mode,)));
                    std::future::poll_fn(|cx| {
                        assert!(pending.as_mut().poll(cx).is_pending());
                        let mut s = trace.lock().unwrap();
                        if s.ack {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    // Canonical ACK is observed before B's provider is released. Resource
                    // counters are queued through concurrent APIs, outside host callbacks.
                    let mut values = [Val::Bool(false)];
                    stats
                        .call_concurrent(accessor, &[], &mut values)
                        .await
                        .unwrap();
                    assert_stats(
                        &values,
                        [4 * completed + 3, 2 * completed + 2, 2 * completed + 1, 1],
                    );
                    if observe {
                        assert_ne!(
                            memory
                                .unwrap()
                                .call_concurrent(accessor, ())
                                .await
                                .unwrap()
                                .0,
                            0
                        );
                        assert_eq!(
                            operations
                                .unwrap()
                                .call_concurrent(accessor, ())
                                .await
                                .unwrap()
                                .0,
                            (128u64 << 32) | 1
                        );
                        for (i, d) in drivers.iter().enumerate() {
                            assert_eq!(
                                d.call_concurrent(accessor, ()).await.unwrap().0,
                                u32::from(i == if distinct { 1 } else { 0 })
                            );
                        }
                    }
                    {
                        let mut s = trace.lock().unwrap();
                        assert!(s.ack && !s.released);
                        assert!(
                            !s.returned.contains(&("work", 2)) && !s.drops.contains(&("work", 2))
                        );
                        s.released = true;
                        s.wake();
                    }
                    pending.await
                }))
                .unwrap()
                .unwrap()
                .0;
                assert_eq!(result, if distinct { 202 } else { 102 });
                store.gc(None).unwrap();
                completed += 1;
                let mut values = [Val::Bool(false)];
                drive(stats.call_async(&mut store, &[], &mut values)).unwrap();
                assert_stats(&values, [4 * completed, 2 * completed, 2 * completed, 0]);
                {
                    let s = trace.lock().unwrap();
                    assert!(s.ack);
                    assert_eq!(s.done, [1, 2]);
                    let mut starts = s.starts.clone();
                    let mut drops = s.drops.clone();
                    starts.sort();
                    drops.sort();
                    assert_eq!(
                        starts,
                        [("cleanup", 1), ("cleanup", 2), ("work", 1), ("work", 2)]
                    );
                    assert_eq!(drops, starts);
                    assert_eq!(s.returned.contains(&("work", 1)), mode == 1);
                }
                if observe {
                    assert_eq!(
                        drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                        0
                    );
                    assert_eq!(
                        drive(operations.unwrap().call_async(&mut store, ()))
                            .unwrap()
                            .0,
                        128u64 << 32
                    );
                    for d in &drivers {
                        assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                    }
                }
                println!(
                    "mixed-resource-event6 observed={observe} distinct={distinct} mode={mode} actual-ack=true rust-opened={} rust-dropped={} rust-live=0 native-drops=4 target-dropped-before-ack=true sibling-retained-until-release=true",
                    2 * completed,
                    2 * completed
                );
            }
        }
    }
}

fn native_linker(trace: Arc<Mutex<Trace>>, source_child: bool) -> Linker<()> {
    let mut linker = Linker::<()>::new(engine());
    for phase in if source_child {
        vec!["work", "cleanup", "control"]
    } else {
        vec!["work", "cleanup"]
    } {
        let native = trace.clone();
        linker
            .root()
            .func_new_concurrent(phase, move |accessor, _, params, results| {
                let [Val::U32(ticket), Val::U32(mode), Val::String(label)] = params else {
                    panic!("complete native request")
                };
                let (ticket, mode, label) = (*ticket, *mode, label.clone());
                assert!((1..=2).contains(&ticket));
                assert_eq!(
                    label,
                    format!(
                        "request-λ𝄞-{ticket}-{mode}{}",
                        match phase {
                            "cleanup" => "|finally",
                            "control" => "|control",
                            _ => "",
                        }
                    )
                );
                {
                    let mut s = native.lock().unwrap();
                    assert_eq!(s.mode, mode);
                    assert!(!s.starts.contains(&(phase, ticket)));
                    s.starts.push((phase, ticket));
                    s.wake();
                }
                let native = native.clone();
                let operation = Operation(phase, ticket, native.clone());
                Box::pin(async move {
                    let _operation = operation;
                    let mut first = true;
                    std::future::poll_fn(|cx| {
                        let mut s = native.lock().unwrap();
                        if first {
                            first = false;
                            s.polled.push((phase, ticket));
                            s.wake();
                            s.wakers.push(cx.waker().clone());
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                        let complete = match (phase, ticket) {
                            ("work", 1) => mode % 2 == 1 && s.polled.contains(&("work", 2)),
                            ("work", 2) | ("cleanup", 2) => s.released,
                            ("cleanup", 1) => s.ready,
                            ("control", 1) => {
                                s.polled.contains(&("work", 2))
                                    && s.polled.contains(&(
                                        if s.mode % 2 == 0 { "work" } else { "cleanup" },
                                        1,
                                    ))
                            }
                            _ => unreachable!(),
                        };
                        if complete {
                            Poll::Ready(())
                        } else {
                            s.wakers.push(cx.waker().clone());
                            Poll::Pending
                        }
                    })
                    .await;
                    accessor
                        .with(|mut access| access.as_context_mut().gc(None))
                        .unwrap();
                    results[0] = Val::String(format!("{label}|reply"));
                    let mut s = native.lock().unwrap();
                    s.returned.push((phase, ticket));
                    s.wake();
                    Ok(())
                })
            })
            .unwrap();
    }
    let native = trace.clone();
    linker
        .root()
        .func_new("done", move |mut ctx, _, params, results| {
            let [Val::U32(ticket)] = params else {
                panic!("done ticket")
            };
            assert!(results.is_empty());
            {
                let mut s = native.lock().unwrap();
                assert!(s.returned.contains(&("cleanup", *ticket)));
                assert!(!s.done.contains(ticket));
                s.done.push(*ticket);
            }
            ctx.gc(None)?;
            Ok(())
        })
        .unwrap();
    if !source_child {
        let native = trace.clone();
        linker
            .root()
            .func_new("ready", move |_, _, params, results| {
                assert!(params.is_empty());
                let mut s = native.lock().unwrap();
                let ready = s.polled.contains(&("work", 2))
                    && s.polled
                        .contains(&(if s.mode == 0 { "work" } else { "cleanup" }, 1));
                if ready {
                    s.ready = true;
                    s.wake();
                }
                results[0] = Val::U32(u32::from(ready));
                Ok(())
            })
            .unwrap();
        let native = trace.clone();
        linker
            .root()
            .func_new("ack", move |mut ctx, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                {
                    let s = native.lock().unwrap();
                    assert!(s.ready && !s.ack && !s.released);
                    assert_eq!(s.done, [1]);
                    assert!(
                        s.returned.contains(&("cleanup", 1))
                            && s.drops.contains(&("cleanup", 1))
                            && s.drops.contains(&("work", 1))
                    );
                    assert!(
                        !s.returned.contains(&("work", 2))
                            && !s.drops.contains(&("work", 2))
                            && !s.starts.contains(&("cleanup", 2))
                    );
                }
                ctx.gc(None)?;
                let mut s = native.lock().unwrap();
                s.ack = true;
                s.wake();
                Ok(())
            })
            .unwrap();
    }
    if source_child {
        let native = trace.clone();
        linker
            .root()
            .func_new("latch", move |mut ctx, _, params, results| {
                assert!(params.is_empty() && results.is_empty());
                {
                    let mut s = native.lock().unwrap();
                    assert!(!s.ready && !s.released);
                    assert!(
                        s.returned.contains(&("control", 1)) && s.drops.contains(&("control", 1))
                    );
                    assert!(s.polled.contains(&("work", 2)) && !s.returned.contains(&("work", 2)));
                    assert!(!s.returned.contains(&("cleanup", 1)));
                    s.ready = true;
                    s.wake();
                }
                ctx.gc(None)?;
                Ok(())
            })
            .unwrap();
    }
    linker
}

#[test]
fn source_child_cancellation_closes_its_resource_while_sibling_stays_pending() {
    // Parent catches cancellation of its owned child and returns a declared
    // typed error. This is distinct from canonical cancellation of the root.
    let text = SOURCE.replace(
        "(defn run [ticket mode] (invoke-pair ticket mode 100))\n(defn run-alt [ticket mode] (invoke-pair ticket mode 200))",
        r#"(defn wrap [ticket mode offset]
 (future
  (let [child (invoke-pair ticket mode offset)]
   (if (== ticket 1)
    (let [label (str "request-λ𝄞-" ticket "-" mode "|control")]
     (if (= (await (host/control ticket mode label)) (str label "|reply")) nil
      (throw "source cancellation control crossed"))
     (if (suss.async/cancel! child) nil (throw "child was not pending"))
     (sync/latch)) nil)
   (try [:ok (await child)]
    (catch :default error
     (if (== ticket 1) [:err (str "cancelled|" ticket "|" mode)] (throw error)))))))
(defn run [ticket mode] (wrap ticket mode 100))
(defn run-alt [ticket mode] (wrap ticket mode 200))"#,
    );
    assert!(text.contains("child was not pending"));
    let world = WORLD.replace("->u32;", "->result<u32,string>;").replace(
        " import done:",
        " import control:async func(ticket:u32,mode:u32,label:string)->string;\n import latch:func();\n import done:",
    );
    let (original, rust) = prepare(&text, &world, true);
    let observed = async_ownership_stats::instrument(&canonical_stats::instrument(&original));
    assert!(observed.starts_with(&original));
    let scopes = std::env::var("SUSS_MIXED_RESOURCE_CANCEL_SCOPES")
        .map_or(10_000, |v| v.parse::<u32>().unwrap());
    assert!(scopes >= 16);
    for (observe, suss) in [(false, original), (true, observed)] {
        artifact(
            if observe {
                "mixed-resource-source-cancel-observed"
            } else {
                "mixed-resource-source-cancel-original"
            },
            &suss,
        );
        let bytes = caller(
            include_bytes!("../fixtures/source_child_resource_cancel_pair.wasm"),
            &rust,
            &suss,
        );
        artifact(
            if observe {
                "mixed-resource-source-cancel-caller-observed"
            } else {
                "mixed-resource-source-cancel-caller-original"
            },
            &bytes,
        );
        let component = Component::new(engine(), &bytes).unwrap();
        let mut names = component
            .component_type()
            .imports(engine())
            .map(|(n, _)| n.to_owned())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["cleanup", "control", "done", "latch", "work"]);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let linker = native_linker(trace.clone(), true);
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker.instantiate_async(&mut store, &component)).unwrap();
        let run_index = member(instance, &mut store, "source-view", "run");
        let alt_index = member(instance, &mut store, "source-view", "run-alt");
        type Reply = Result<u32, String>;
        let run = instance
            .get_typed_func::<(u32, u32), (Reply,)>(&mut store, run_index)
            .unwrap();
        let alt = instance
            .get_typed_func::<(u32, u32), (Reply,)>(&mut store, alt_index)
            .unwrap();
        let rust_view = instance
            .get_export_index(&mut store, None, "rust-view")
            .unwrap();
        let provider = instance
            .get_export_index(&mut store, Some(&rust_view), PROVIDER)
            .unwrap();
        let stats_index = instance
            .get_export_index(&mut store, Some(&provider), "statistics")
            .unwrap();
        let stats = instance.get_func(&mut store, stats_index).unwrap();
        let memory = observe.then(|| {
            let i = member(instance, &mut store, "source-view", "canonical-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let operations = observe.then(|| {
            let i = member(instance, &mut store, "source-view", "async-ownership-stats");
            instance
                .get_typed_func::<(), (u64,)>(&mut store, i)
                .unwrap()
        });
        let drivers = if observe {
            ["async-retirement-stats", "async-retirement-stats-1"]
                .into_iter()
                .map(|n| {
                    let i = member(instance, &mut store, "source-view", n);
                    instance
                        .get_typed_func::<(), (u32,)>(&mut store, i)
                        .unwrap()
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for scope in 0..scopes {
            let mode = scope;
            let distinct = scope % 3 != 0;
            let second = if distinct { alt } else { run };
            *trace.lock().unwrap() = Trace {
                mode,
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            drive(store.run_concurrent(async |accessor| {
                let mut a = pin!(run.call_concurrent(accessor, (1, mode)));
                let mut b = pin!(second.call_concurrent(accessor, (2, mode)));
                std::future::poll_fn(|cx| {
                    assert!(a.as_mut().poll(cx).is_pending());
                    assert!(b.as_mut().poll(cx).is_pending());
                    let mut s = trace.lock().unwrap();
                    if s.ready {
                        Poll::Ready(())
                    } else {
                        s.wakers.push(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                let result = a.as_mut().await.unwrap().0;
                assert_eq!(result, Err(format!("cancelled|1|{mode}")));
                {
                    let s = trace.lock().unwrap();
                    assert!(s.ready && !s.released);
                    assert_eq!(s.done, [1]);
                    assert!(
                        s.returned.contains(&("cleanup", 1))
                            && s.drops.contains(&("cleanup", 1))
                            && s.drops.contains(&("work", 1))
                    );
                    assert!(!s.returned.contains(&("work", 2)) && !s.drops.contains(&("work", 2)));
                }
                let mut values = [Val::Bool(false)];
                stats
                    .call_concurrent(accessor, &[], &mut values)
                    .await
                    .unwrap();
                assert_stats(&values, [4 * scope + 3, 2 * scope + 2, 2 * scope + 1, 1]);
                if observe {
                    assert_ne!(
                        memory
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        0
                    );
                    assert_eq!(
                        operations
                            .unwrap()
                            .call_concurrent(accessor, ())
                            .await
                            .unwrap()
                            .0,
                        (192u64 << 32) | 1
                    );
                    for (i, d) in drivers.iter().enumerate() {
                        assert_eq!(
                            d.call_concurrent(accessor, ()).await.unwrap().0,
                            u32::from(i == if distinct { 1 } else { 0 })
                        );
                    }
                }
                {
                    let mut s = trace.lock().unwrap();
                    s.released = true;
                    s.wake();
                }
                assert_eq!(
                    b.as_mut().await.unwrap().0,
                    Ok(if distinct { 202 } else { 102 })
                );
            }))
            .unwrap();
            store.gc(None).unwrap();
            let mut values = [Val::Bool(false)];
            drive(stats.call_async(&mut store, &[], &mut values)).unwrap();
            assert_stats(
                &values,
                [4 * (scope + 1), 2 * (scope + 1), 2 * (scope + 1), 0],
            );
            {
                let s = trace.lock().unwrap();
                assert_eq!(s.done, [1, 2]);
                let mut starts = s.starts.clone();
                let mut drops = s.drops.clone();
                starts.sort();
                drops.sort();
                assert_eq!(
                    starts,
                    [
                        ("cleanup", 1),
                        ("cleanup", 2),
                        ("control", 1),
                        ("work", 1),
                        ("work", 2)
                    ]
                );
                assert_eq!(drops, starts);
                assert_eq!(s.returned.contains(&("work", 1)), mode % 2 == 1);
            }
            if observe {
                assert_eq!(
                    drive(memory.unwrap().call_async(&mut store, ())).unwrap().0,
                    0
                );
                assert_eq!(
                    drive(operations.unwrap().call_async(&mut store, ()))
                        .unwrap()
                        .0,
                    192u64 << 32
                );
                for d in &drivers {
                    assert_eq!(drive(d.call_async(&mut store, ())).unwrap().0, 0);
                }
            }
            if scope < 4 || scope % 1000 == 999 {
                println!(
                    "mixed-resource-source-cancel observed={observe} scope={scope} distinct={distinct} stage={} rust-live=0 resource-drops={} native-drops=5 sibling-retained-until-release=true",
                    if mode % 2 == 0 {
                        "body"
                    } else {
                        "already-awaited-cleanup"
                    },
                    2 * (scope + 1)
                );
            }
        }
        println!(
            "mixed-resource-source-cancel observed={observe} completed-scopes={scopes} resource-drops={} native-operation-drops={} canonical-observed={observe}",
            2 * scopes,
            5 * scopes
        );
    }
}
