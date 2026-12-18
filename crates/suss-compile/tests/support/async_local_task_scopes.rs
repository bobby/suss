//! Original Suss, MIT OR Apache-2.0. Task-local ownership of Source state.
use super::*;

const WORLD: &str = r#"package test:local-scopes@1.0.0;
interface counters {
 resource counter {constructor(value:u64);read:func()->u64;}
 run:async func(value:u64,mode:u32)->result<u64,string>;
}
world api {import dropped:func(value:u64);import read-probe:func(value:u64);import wait:async func(ticket:u32)->bool;export api:counters;}
"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async])
 (:require-macros [suss.async :refer [future await call-with-task-scope]]))
(defn dropped [state] (host/dropped (:value state)))
(defn destroy [state]
 (dropped state)
 (when (== 12 (:value state))
  (suss.resource/create "api#counter" {:value 13} dropped)))
(defn make [value] (suss.resource/create "api#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn run [value mode]
 (future
  (let [never (future (call-with-task-scope (fn [] (host/read-probe 999) (make 999))))]
   (when-not (and (suss.async/cancel! never) (not (suss.async/cancel! never)))
    (throw "before-entry cancellation")))
  (try
   (call-with-task-scope
    (fn []
     (let [first (make value) before (suss.resource/state first)]
      (call-with-task-scope
       (fn []
        (make 11)
        (await (host/wait mode))
        (make 12)))
      (when-not (identical? before (suss.resource/state first))
       (throw "changed Source state"))
      (try
       (cond (== mode 0) (suss.result/ok (read first))
             (== mode 1) (suss.result/err "typed")
             :else (throw :exit))
       (finally
        (await (future (call-with-task-scope (fn [] (make 14) true))))
        (make 15))))))
   (catch :default e (if (= e :exit) (suss.result/err "exit") (throw e))))))"#;

fn compile_source(program: &str) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, program).unwrap();
    std::fs::write(&wit, WORLD).unwrap();
    let options = AotOptions {
        imports: ["dropped", "read-probe"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("host", n)))
            .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: "wait".into(),
            source: Symbol::namespaced("host", "wait"),
        }],
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            ("run", "run"),
        ]
        .into_iter()
        .map(|(p, n)| (format!("api#{p}"), Symbol::namespaced("app", n)))
        .collect(),
        ..Default::default()
    };
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).map_err(|e| e.to_string())
}

#[test]
fn task_scope_requires_a_zero_argument_function_literal() {
    for invalid in [
        "(host/read-probe 1)",
        "(fn [x] (host/read-probe x))",
        "(fn [])",
    ] {
        let program = SOURCE.replace("(fn [] (host/read-probe 999) (make 999))", invalid);
        let err = compile_source(&program).unwrap_err();
        assert!(
            // The compiled Macro host reports the failure stage and span,
            // without exposing the thrown guest string.
            err.contains("compiled macro invocation: Uncaught language exception at bytes"),
            "{invalid}: {err}"
        );
    }
}

fn exercise(component: &Component, bytes: &[u8], observe: bool, count: usize, fault: bool) {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let mut store = Store::new(engine(), trace.clone());
    let outcome = (|| -> wasmtime::Result<()> {
        store.set_fuel(100_000_000)?;
        let instance = drive(linker_with_fault(fault).instantiate_async(&mut store, component))?;
        let api = instance.get_export_index(&mut store, None, "api").unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&api), "run")
            .unwrap();
        let run =
            instance.get_typed_func::<(u64, u32), (Result<u64, String>,)>(&mut store, index)?;
        let drivers = if observe {
            driver_exports(bytes)
        } else {
            vec![]
        };
        for i in 0..count {
            *trace.lock().unwrap() = Trace::default();
            let value = u64::MAX - (i % 17) as u64;
            let mode = (i % 3) as u32;
            store.set_fuel(100_000_000)?;
            let result = drive(store.run_concurrent(async |accessor| {
                let mut call = pin!(run.call_concurrent(accessor, (value, mode)));
                for _ in 0..32 {
                    std::future::poll_fn(|cx| Poll::Ready(pending(call.as_mut(), cx))).await?;
                    yield_to_store().await;
                    if trace.lock().unwrap().polled.contains(&mode) {
                        break;
                    }
                }
                {
                    let s = trace.lock().unwrap();
                    wasmtime::ensure!(
                        s.polled.contains(&mode) && s.destructors.is_empty(),
                        "scope was not live across Pending"
                    );
                }
                accessor.with(|mut a| a.as_context_mut().gc(None))?;
                release(&trace, mode);
                call.await
            }))??;
            assert!(!fault);
            assert_eq!(
                result.0,
                match mode {
                    0 => Ok(value),
                    1 => Err("typed".to_owned()),
                    _ => Err("exit".to_owned()),
                }
            );
            {
                let s = trace.lock().unwrap();
                assert!(s.reads.is_empty());
                assert_eq!(s.returned, [mode]);
                assert_eq!(s.io_drops, [mode]);
                assert_eq!(s.destructors, [12, 11, 14, 15, 13, value]);
            }
            if observe {
                for (name, bound) in [
                    ("canonical-stats", 0),
                    ("async-ownership-stats", 64),
                    ("owned-result-stats", 2),
                    ("task-scope-stats", 0),
                ] {
                    let f = instance.get_typed_func::<(), (u64,)>(&mut store, name)?;
                    let n = drive(f.call_async(&mut store, ()))?.0;
                    assert_eq!(n as u32, 0, "{name}");
                    assert!(n >> 32 <= bound, "{name} {n}");
                }
                let stats = instance.get_typed_func::<(), (u64,)>(&mut store, "resource-stats")?;
                let n = drive(stats.call_async(&mut store, ()))?.0;
                assert_eq!(n >> 32, 0);
                assert!(n as u32 <= 4);
                for name in &drivers {
                    let f = instance.get_typed_func::<(), (u32,)>(&mut store, name)?;
                    assert_eq!(drive(f.call_async(&mut store, ()))?.0, 0);
                }
            }
        }
        Ok(())
    })();
    drop(store);
    let s = trace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if fault {
        let error = outcome.unwrap_err();
        assert!(
            format!("{error:#}").contains("local destructor failure"),
            "{error:#}"
        );
        assert_eq!(s.destructors, [12]);
    } else if let Err(e) = outcome {
        panic!("local task scope Store consumed: {e:#} native={s:?}");
    }
    println!(
        "local-task-scopes observed={observe} fault={fault} iterations={count} explicit-drops={}",
        if fault { 1 } else { count * 6 }
    );
}

#[test]
fn task_scope_restores_parent_before_source_destructors_and_drains_cleanup_children() {
    let count = std::env::var("SUSS_TASK_SCOPE_SCOPES").map_or(10000usize, |s| s.parse().unwrap());
    assert!(count >= 16);
    if let Some(dir) = std::env::var_os("SUSS_ASYNC_LOCAL_ARTIFACT_DIR") {
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("task-local.sus"), SOURCE).unwrap();
        std::fs::write(dir.join("task-local.wit"), WORLD).unwrap();
    }
    let original = compile_source(SOURCE).unwrap();
    let observed = local_resource_stats::instrument(&async_owned_result_stats::with_scopes(
        &async_ownership_stats::instrument(&canonical_stats::instrument(&original)),
    ));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("task-local-observed-{observe}"), &bytes);
        let component = Component::new(engine(), &bytes).unwrap();
        exercise(&component, &bytes, observe, count, false);
        exercise(&component, &bytes, observe, 1, true);
    }
}
