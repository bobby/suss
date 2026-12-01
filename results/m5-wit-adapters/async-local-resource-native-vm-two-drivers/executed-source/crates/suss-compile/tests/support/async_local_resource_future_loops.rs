//! Minimize the loop-placement failure without resource declarations or handles.
//! Original Suss regression, MIT OR Apache-2.0.
use super::*;
#[test]
fn source_future_doseq_runs_each_iteration_without_resource_adapters() {
    let schema = "package test:future-loop; world api {import read-probe:func(value:u64);export run:async func()->u32;export tick:func()->u32;}";
    let program = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future]]))
(def held (atom nil))
(defn tick [] (suss.internal.async/status @held))
(defn run [] (let [task (future (doseq [value [11 22]] (host/read-probe value)) (host/read-probe 99) 7)] (reset! held task) task))"#;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, program).unwrap();
    std::fs::write(&wit, schema).unwrap();
    let options = AotOptions {
        imports: vec![(
            "read-probe".into(),
            Symbol::namespaced("host", "read-probe"),
        )],
        exports: ["run", "tick"]
            .into_iter()
            .map(|n| (n.into(), Symbol::namespaced("app", n)))
            .collect(),
        ..Default::default()
    };
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    println!(
        "public-file-aot ordinary-future-doseq compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(program),
        Sha256::digest(schema)
    );
    artifact("ordinary-future-doseq", &bytes);
    let component = Component::new(engine(), &bytes).unwrap();
    let trace = Arc::new(Mutex::new(Trace::default()));
    let mut store = Store::new(engine(), trace.clone());
    store.set_fuel(100_000_000).unwrap();
    macro_rules! healthy {
        ($v:expr) => {
            match $v {
                Ok(v) => v,
                Err(e) => {
                    drop(store);
                    let native = trace
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    panic!("ordinary loop Store consumed: {e:#}; native={native:?}")
                }
            }
        };
    }
    let instance = healthy!(drive(linker().instantiate_async(&mut store, &component)));
    let run = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, "run"));
    let tick = healthy!(instance.get_typed_func::<(), (u32,)>(&mut store, "tick"));
    let result = drive(store.run_concurrent(async |accessor| {
        let mut call = pin!(run.call_concurrent(accessor, ()));
        let mut last_status=999;
        for _ in 0..256 {
            if let Some(result) = std::future::poll_fn(|cx| {
                Poll::Ready(match call.as_mut().poll(cx) {
                    Poll::Ready(v) => Some(v),
                    Poll::Pending => None,
                })
            })
            .await
            {
                wasmtime::ensure!(result?.0 == 7, "ordinary loop result changed");
                wasmtime::ensure!(
                    trace.lock().unwrap().reads == [11, 22,99],
                    "ordinary doseq did not execute both iterations"
                );
                return Ok(());
            }
            last_status=tick.call_concurrent(accessor,()).await?.0;
            yield_to_store().await;
        }
        Err(wasmtime::Error::msg(format!("ordinary Source future doseq did not finish within256driver turns; Source-future-status={last_status}")))
    }))
    .and_then(|v| v);
    healthy!(result);
    drop(store);
    assert_eq!(trace.lock().unwrap().reads, [11, 22, 99]);
    println!(
        "ordinary-future-doseq resource-declarations=0 Source-result=7 native-iterations=[11,22] actual-runtime=true"
    );
}
