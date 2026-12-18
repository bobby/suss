//! Distinct nominal resource types from two instances of one imported interface.
//! Native Rust wrapper types independently enforce provider/type identity.
use super::*;
const WIT: &str = r#"package test:async-owned-contexts@1.0.0;
interface objects {
 resource counter;
 resource other;
 make:async func(value:u64,ticket:u32)->own<counter>;
 make-other:async func(value:u64,ticket:u32)->own<other>;
 send:async func(value:own<counter>,ticket:u32)->own<counter>;
 consume:async func(value:own<counter>,ticket:u32)->u64;
}
world api {
 import left:objects;import right:objects;
 export run:async func(left-value:u64,right-value:u64,other-value:u64)->tuple<u64,u64>;
}"#;
const SOURCE: &str = r#"(ns app (:require [left] [right] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn reject [f] (when-not (rejected f) (throw "wrong context/type or stale owner accepted")))
(defn run [lv rv ov]
 (future
  (let [l (await (left/make lv 10)) r (await (right/make rv 20)) o (await (left/make-other ov 30))]
   (reject (fn [] (left/send r 901)))
   (reject (fn [] (right/send l 902)))
   (reject (fn [] (left/send o 903)))
   (suss.resource/close! o)
   (let [lf (left/send l 40) rf (right/send r 50)]
    (reject (fn [] (left/send l 904)))
    (reject (fn [] (right/send r 905)))
    (let [ll (await lf) rr (await rf)]
     (reject (fn [] (left/send rr 906)))
     (reject (fn [] (right/send ll 907)))
     (reject (fn [] (left/send l 908)))
     (reject (fn [] (right/send r 909)))
     (let [lc (left/consume ll 60) rc (right/consume rr 70)]
      (reject (fn [] (left/send ll 910)))
      (reject (fn [] (right/send rr 911)))
      (list (await lc) (await rc))))))))"#;

fn compile() -> Vec<u8> {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        async_imports: ["left", "right"]
            .into_iter()
            .flat_map(|side| {
                ["make", "make-other", "send", "consume"]
                    .into_iter()
                    .map(move |name| AsyncImportMapping {
                        wit_name: format!("{side}#{name}"),
                        source: Symbol::namespaced(side, name),
                    })
            })
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty());
    assert_eq!(options.async_imports.len(), 8);
    println!(
        "public-file-aot async-owned-contexts named-instances=2 distinct-resource-types=4 zero-sync=true compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    bytes
}
trait Flavor: Send + Sync + 'static {
    fn wrap(owner: HostCounter) -> Self;
    fn unwrap(self) -> HostCounter;
}
macro_rules! flavor {
    ($name:ident) => {
        struct $name(HostCounter);
        impl Flavor for $name {
            fn wrap(owner: HostCounter) -> Self {
                Self(owner)
            }
            fn unwrap(self) -> HostCounter {
                self.0
            }
        }
    };
}
flavor!(LeftCounter);
flavor!(RightCounter);
flavor!(LeftOther);
flavor!(RightOther);

fn begin<M: Flavor>(
    accessor: &wasmtime::component::Accessor<State>,
    resource: Resource<M>,
    ticket: u32,
) -> wasmtime::Result<Operation> {
    assert!(resource.owned());
    if ticket >= 900 {
        return Err(wasmtime::Error::msg(
            "invalid context call entered native provider",
        ));
    }
    let temporary = accessor.with(|mut access| {
        let mut ctx = access.as_context_mut();
        let owner = ctx.data_mut().table.delete(resource)?.unwrap();
        // This temporary is an actual typed native table entry; neither source
        // nor canonical glue sees a fabricated successful resource handle.
        Ok::<_, wasmtime::Error>(ctx.data_mut().table.push(owner)?)
    })?;
    Ok(take(accessor, temporary, ticket))
}
fn return_owner<M: Flavor>(
    accessor: &wasmtime::component::Accessor<State>,
    owner: HostCounter,
) -> wasmtime::Result<Resource<M>> {
    accessor.with(|mut access| {
        let mut ctx = access.as_context_mut();
        let resource = ctx.data_mut().table.push(M::wrap(owner))?;
        ctx.data_mut().peak_rep = ctx.data().peak_rep.max(resource.rep());
        ctx.gc(None)?;
        Ok(resource)
    })
}
fn resource<M: Flavor>(linker: &mut Linker<State>, instance: &str, name: &str) {
    linker
        .instance(instance)
        .unwrap()
        .resource(
            name,
            ResourceType::host::<M>(),
            |mut ctx: StoreContextMut<'_, State>, rep| {
                let owner = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<M>::new_own(rep))?
                    .unwrap();
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(owner.id);
                drop(owner);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
}
fn provider<M: Flavor, O: Flavor>(linker: &mut Linker<State>, name: &str) {
    resource::<M>(linker, name, "counter");
    resource::<O>(linker, name, "other");
    let mut instance = linker.instance(name).unwrap();
    instance
        .func_wrap_concurrent("make", |accessor, (value, ticket): (u64, u32)| {
            let owner = accessor.with(|mut access| fresh(&mut access.as_context_mut(), value));
            Box::pin(async move {
                let mut operation = take(accessor, owner?, ticket);
                wait(&mut operation).await;
                let owner = operation.owner.take().unwrap();
                let result = return_owner::<M>(accessor, owner)?;
                operation.trace.lock().unwrap().returned.push(ticket);
                Ok((result,))
            })
        })
        .unwrap();
    instance
        .func_wrap_concurrent("make-other", |accessor, (value, ticket): (u64, u32)| {
            let owner = accessor.with(|mut access| fresh(&mut access.as_context_mut(), value));
            Box::pin(async move {
                let mut operation = take(accessor, owner?, ticket);
                wait(&mut operation).await;
                let owner = operation.owner.take().unwrap();
                let result = return_owner::<O>(accessor, owner)?;
                operation.trace.lock().unwrap().returned.push(ticket);
                Ok((result,))
            })
        })
        .unwrap();
    instance
        .func_wrap_concurrent("send", |accessor, (owner, ticket): (Resource<M>, u32)| {
            let operation = begin(accessor, owner, ticket);
            Box::pin(async move {
                let mut operation = operation?;
                wait(&mut operation).await;
                let owner = operation.owner.take().unwrap();
                let result = return_owner::<M>(accessor, owner)?;
                operation.trace.lock().unwrap().returned.push(ticket);
                Ok((result,))
            })
        })
        .unwrap();
    instance
        .func_wrap_concurrent(
            "consume",
            |accessor, (owner, ticket): (Resource<M>, u32)| {
                let operation = begin(accessor, owner, ticket);
                Box::pin(async move {
                    let mut operation = operation?;
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let value = owner.value;
                    drop(owner);
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((value,))
                })
            },
        )
        .unwrap();
}
fn linker() -> Linker<State> {
    let mut linker = Linker::new(engine());
    provider::<LeftCounter, LeftOther>(&mut linker, "left");
    provider::<RightCounter, RightOther>(&mut linker, "right");
    linker
}
#[test]
fn named_instances_and_resource_types_reject_wrong_owners_before_handoff() {
    let original = compile();
    let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
        &canonical_stats::instrument(&original),
    ));
    assert!(observed.starts_with(&original));
    for (observe, bytes) in [(false, original), (true, observed)] {
        artifact(&format!("async-owned-contexts-observed-{observe}"), &bytes);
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
        let instance = drive(linker().instantiate_async(&mut store, &component)).unwrap();
        let run = instance
            .get_typed_func::<(u64, u64, u64), ((u64, u64),)>(&mut store, "run")
            .unwrap();
        for scope in 0..16usize {
            let left = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
            let right = [
                u64::MAX - 17,
                (1u64 << 63) + 11,
                9007199254740995,
                1,
                88,
                1024,
                57,
            ][scope % 7];
            let other = [0, u64::MAX, 9007199254740997][scope % 3];
            *trace.lock().unwrap() = Trace {
                released: [10, 20, 30, 40, 50, 60, 70].into_iter().collect(),
                ..Default::default()
            };
            store.set_fuel(100_000_000).unwrap();
            match drive(run.call_async(&mut store, (left, right, other))) {
                Ok((values,)) => assert_eq!(values, (left, right)),
                Err(error) => {
                    drop(store);
                    let s = trace.lock().unwrap();
                    eprintln!(
                        "failed-context-store-consumed starts={:?} returned={:?} canonical={:?} backing={:?} io={:?} live={:?}",
                        s.starts,
                        s.returned,
                        s.canonical_drops,
                        s.backing_drops,
                        s.io_drops,
                        s.live
                    );
                    panic!("async owned nominal contexts failed: {error:#}");
                }
            }
            store.gc(None).unwrap();
            assert!(store.data().table.is_empty());
            {
                let s = trace.lock().unwrap();
                let l = s.starts[&10];
                let r = s.starts[&20];
                let o = s.starts[&30];
                assert_eq!((l.1, r.1, o.1), (left, right, other));
                assert_eq!(s.starts[&40], l);
                assert_eq!(s.starts[&60], l);
                assert_eq!(s.starts[&50], r);
                assert_eq!(s.starts[&70], r);
                let expected = vec![10, 20, 30, 40, 50, 60, 70];
                assert_eq!(s.starts.keys().copied().collect::<Vec<_>>(), expected);
                assert_eq!(s.polled.iter().copied().collect::<Vec<_>>(), expected);
                let mut returned = s.returned.clone();
                returned.sort();
                assert_eq!(returned, expected);
                let mut io = s.io_drops.clone();
                io.sort();
                assert_eq!(io, expected);
                assert_eq!(s.canonical_drops, vec![o.0]);
                let mut backing = s.backing_drops.clone();
                backing.sort();
                let mut ids = vec![l.0, r.0, o.0];
                ids.sort();
                assert_eq!(backing, ids);
                assert!(s.live.is_empty());
            }
            if observe {
                for name in [
                    "canonical-stats",
                    "async-ownership-stats",
                    "owned-result-stats",
                ] {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, name)
                        .unwrap();
                    let n = drive(f.call_async(&mut store, ())).unwrap().0;
                    if scope == 0 {
                        println!(
                            "async-owned-context-counter name={name} packed={n} capacity={} live={}",
                            n >> 32,
                            n & 0xffff_ffff
                        );
                    }
                    if name == "canonical-stats" {
                        assert_eq!(n, 0);
                    } else {
                        assert_eq!(n & 0xffff_ffff, 0);
                        if name == "owned-result-stats" {
                            assert!(n >> 32 <= 2, "owned result lease capacity: {n}");
                        } else {
                            // Eight actual callable journals, each with its
                            // documented fixed64 slots, contribute to this sum.
                            assert_eq!(n >> 32, 8 * 64);
                        }
                    }
                }
                let f = instance
                    .get_typed_func::<(), (u32,)>(&mut store, "async-retirement-stats")
                    .unwrap();
                assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0);
            }
            assert!(store.data().peak_rep <= 2);
        }
        println!(
            "async-owned-contexts observed={observe} scopes=16 named-instances=2 distinct-native-resource-types=4 wrong-provider-and-type-rejected=true moved-aliases-rejected=true exact-physical-identities=true live=0 native-slots<=3 lease-slots<=2-if-observed"
        );
    }
}
