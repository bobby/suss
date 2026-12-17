//! Source-free pinned SDK future lifecycle control; Suss acceptance is separate.
//! Original Suss test code, MIT OR Apache-2.0.
use crate::typed_wit::{drive_for, engine, verified_component};
use std::{future::Future, path::Path, time::Duration};
use wasmtime::{
    Store,
    component::{Component, ComponentType, Lift, Linker},
};
fn drive<T>(f: impl Future<Output = wasmtime::Result<T>>) -> wasmtime::Result<T> {
    drive_for(f, Duration::from_secs(30))
}
#[derive(Debug, ComponentType, Lift)]
#[component(record)]
struct Outcome {
    scope: u32,
    mode: u32,
    value: u64,
    #[component(name = "write-pending")]
    write_pending: u32,
    #[component(name = "read-pending")]
    read_pending: u32,
    fallbacks: u32,
}
#[test]
fn pinned_sdk_future_completion_fallback_close_and_cancel_controls() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wit-future-controls");
    let bytes = verified_component(&fixture, "control");
    let component = Component::new(engine(), &bytes).unwrap();
    for mode in 0..6u32 {
        let mut store = Store::new(engine(), ());
        store.set_fuel(100_000_000).unwrap();
        macro_rules! healthy {($value:expr)=>{match $value {Ok(value)=>value,Err(error)=>{drop(store);panic!("SDK future entire failed Store consumed before Native-only traces: {error:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let exercise =
            healthy!(instance.get_typed_func::<(u32, u32), (Outcome,)>(&mut store, "exercise"));
        let (mut writes, mut reads, mut defaults) = (0, 0, 0);
        for scope in 0..16u32 {
            store.set_fuel(100_000_000).unwrap();
            let result = healthy!(drive(exercise.call_async(&mut store, (scope, mode)))).0;
            assert_eq!((result.scope, result.mode), (scope, mode));
            assert_eq!(
                result.value,
                if mode == 1 {
                    u64::MAX - 31
                } else {
                    u64::MAX - u64::from(scope)
                }
            );
            assert_eq!(result.fallbacks, u32::from(mode == 1));
            if mode == 4 {
                assert!(result.write_pending >= 1)
            }
            if mode == 5 {
                assert!(result.read_pending >= 1)
            }
            writes += result.write_pending;
            reads += result.read_pending;
            defaults += result.fallbacks;
            healthy!(store.gc(None));
        }
        println!(
            "typed-future-SDK-control mode={mode} independently-decoded-scopes=16 write-Pending-observations={writes} read-Pending-observations={reads} explicit-fallback-invocations={defaults} Suss-components=0 public-Suss-future-acceptance=false global-endpoint-counts-unassessed=true"
        );
    }
    println!(
        "typed-future-SDK-control modes=6 independently-decoded-scopes=96 source-components=0 not-public-Suss-acceptance=true"
    );
}
