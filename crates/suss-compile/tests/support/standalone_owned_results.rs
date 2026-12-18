//! Actual malformed owned export results fail before a typed caller receives owners.
use super::*;
const PROGRAM: &str = r#"(ns app (:require [left] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn stale [] false)
(defn run [packet]
 (future
  (let [packet (await (future packet)) ls (:left packet) a (nth ls 0)]
   (case (nth (:info packet) 0)
    0 packet
    1 (assoc packet :left (list a a))
    2 (assoc packet :left (list a (:right packet)))
    3 (assoc packet :left (list a (:other packet)))
    4 (assoc packet :left (list a))
    5 (assoc packet :info (list -1 "bad-u64"))
    6 (assoc packet :info (list 6 :not-a-string))
    7 (dissoc packet :right)
    8 (assoc packet :unexpected true)
    9 (do (left/take ls (list 10 true)) packet)
    10 (do (suss.resource/close! (:other packet)) packet)
    (throw "unselected malformed-result fixture mode")))))"#;
#[test]
fn malformed_standalone_owned_results_never_reach_the_caller_or_replay_disposal() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = super::authority::options();
    assert!(options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-malformed-results compiler-source-sha256={} async-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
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
    let engine = Engine::new(&config).unwrap();
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(
            &format!("standalone-malformed-results-observed-{observe}"),
            &bytes,
        );
        let component = Component::new(&engine, &bytes).unwrap();
        for mode in 0..=10u64 {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                &engine,
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                },
            );
            store.set_fuel(100_000_000).unwrap();
            let instance =
                drive(linker(&engine).instantiate_async(&mut store, &component)).unwrap();
            let entry = instance
                .get_export_index(&mut store, None, "entry")
                .unwrap();
            let index = instance
                .get_export_index(&mut store, Some(&entry), "run")
                .unwrap();
            let run = instance
                .get_typed_func::<(Parcel,), (Parcel,)>(&mut store, index)
                .unwrap();
            let info = (mode, format!("malformed-result-λ𝄞-{mode}"));
            let packet = Parcel {
                left: (
                    owner(&mut store, 1, u64::MAX),
                    owner(&mut store, 2, 9_007_199_254_740_995),
                ),
                right: owner(&mut store, 3, (1u64 << 63) + 11),
                other: owner(&mut store, 4, u64::MAX - 17),
                info: info.clone(),
            };
            let expected = trace.lock().unwrap().live.clone();
            let result = drive(run.call_async(&mut store, (packet,)));
            if mode == 0 {
                let packet = match result {
                    Ok((packet,)) => packet,
                    Err(error) => {
                        drop(store);
                        panic!(
                            "valid result control failed; Store consumed before Rust trace={:?}; error={error:#}",
                            trace.lock().unwrap()
                        );
                    }
                };
                assert_eq!(packet.info, info);
                check(&store, &packet.left.0, 1, &expected);
                check(&store, &packet.left.1, 2, &expected);
                check(&store, &packet.right, 3, &expected);
                check(&store, &packet.other, 4, &expected);
                drop(store.data_mut().table.delete(packet.left.0).unwrap());
                drop(store.data_mut().table.delete(packet.left.1).unwrap());
                drop(store.data_mut().table.delete(packet.right).unwrap());
                drop(store.data_mut().table.delete(packet.other).unwrap());
                store.gc(None).unwrap();
                assert!(store.data().table.is_empty());
                if observe {
                    for name in [
                        "canonical-stats",
                        "async-ownership-stats",
                        "owned-result-stats",
                    ] {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0, "{name}");
                    }
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
                }
                drop(store);
                println!(
                    "standalone-result-valid-control observed={observe} physical-owner-return=true caller-disposals=4 healthy-roots=0-if-observed"
                );
            } else {
                // Expected malformed boundary failures still retire the whole Store first.
                drop(store);
                let message = match result {
                    Err(error) => format!("{error:#}"),
                    Ok(_) => panic!(
                        "malformed result mode={mode} reached typed caller after Store consumption; Rust-only trace={:?}",
                        trace.lock().unwrap()
                    ),
                };
                println!(
                    "standalone-result-store-consumed observed={observe} mode={mode} error={message}"
                );
                assert!(
                    message.contains("unreachable") || message.contains("exception"),
                    "expected actual boundary failure: {message}"
                );
            }
            let t = trace.lock().unwrap();
            assert!(t.live.is_empty());
            let mut dropped = t.drops.clone();
            dropped.sort();
            assert_eq!(dropped, [1, 2, 3, 4]);
            assert!(t.reads.is_empty());
            assert_eq!(t.takes, if mode == 9 { vec![(1, 2)] } else { vec![] });
            assert_eq!(t.canonical_drops, if mode == 10 { vec![4] } else { vec![] });
            println!(
                "standalone-result-rust-trace observed={observe} mode={mode} backing={:?} canonical={:?} takes={:?} live=0",
                t.drops, t.canonical_drops, t.takes
            );
        }
    }
}
