//! Contextual identities and complete argument validation with zero async imports.
use super::*;
use std::{collections::BTreeMap, sync::Mutex};
const LEFT: &str = "test:standalone-contexts/left@1.2.3";
const RIGHT: &str = "test:standalone-contexts/right@1.2.3";
const WIT: &str = r#"package test:standalone-contexts@1.2.3;
interface left {
 resource counter; resource other;
 read:func(value:borrow<counter>)->u64;
 read-other:func(value:borrow<other>)->u64;
 take:func(values:tuple<own<counter>,own<counter>>,info:tuple<u64,bool>)->tuple<own<counter>,own<counter>>;
}
interface right {resource counter;read:func(value:borrow<counter>)->u64;}
interface service {
 use left.{counter as lc,other as lo};use right.{counter as rc};
 record parcel {left:tuple<own<lc>,own<lc>>,right:own<rc>,other:own<lo>,info:tuple<u64,string>}
 run:async func(value:parcel)->parcel;
 stale:func()->bool;
}
world api {import left;import right;export entry:service;}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defmacro runtime-scope [body] `(suss.resource/call-with-scope (fn [] ~body)))
(def saved nil) (def effects (atom []))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(def import-sealed (rejected (fn [] (set! left/take identity))))
(defn reject [f] (when-not (rejected f) (throw "invalid context/argument accepted")))
(defn mark [label value] (swap! effects conj label) value)
(defn stale []
 (and (rejected (fn [] (left/read (nth saved 0))))
      (rejected (fn [] (left/read (nth saved 1))))
      (rejected (fn [] (right/read (nth saved 2))))
      (rejected (fn [] (left/read-other (nth saved 3))))))
(defn run [packet]
 (future
  (when-not import-sealed (throw "standalone import binding was not sealed during initialization"))
  (let [ls (:left packet) l (nth ls 0) ll (nth ls 1) r (:right packet) o (:other packet)]
   (set! saved [l ll r o])
   (reject (fn [] (left/read r)))
   (reject (fn [] (right/read l)))
   (reject (fn [] (left/read o)))
   (reject (fn [] (left/take (list l l) (list 10 true))))
   (reject (fn [] (left/take (list l r) (list 10 true))))
   (reject (fn [] (left/take (list l o) (list 10 true))))
   (reject (fn [] (left/take (list l) (list 10 true))))
   (reject (fn [] (left/take ls (list "bad" true))))
   (reset! effects [])
   (reject (fn [] (left/take (mark :values ls) (mark :info (list 10 "bad")))))
   (when-not (= @effects [:values :info]) (throw "argument evaluation order changed"))
   (runtime-scope (left/read l)) (left/read ll) (right/read r) (left/read-other o)
   (let [returned (left/take ls (list 10 true))]
    (reject (fn [] (left/read l)))
    (reject (fn [] (left/read ll)))
    (let [settled (await (future returned))]
     (reject (fn [] (left/read l)))
     (reject (fn [] (left/read ll)))
     (assoc packet :left settled))))))"#;
#[derive(Default, Debug)]
struct Trace {
    live: BTreeMap<u32, (u64, usize)>,
    drops: Vec<u32>,
    reads: Vec<u32>,
    takes: Vec<(u32, u32)>,
    canonical_drops: Vec<u32>,
}
struct Backing {
    id: u32,
    value: u64,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Backing {
    fn drop(&mut self) {
        let mut t = self.trace.lock().unwrap();
        assert!(t.live.remove(&self.id).is_some());
        t.drops.push(self.id);
    }
}
trait Flavor: Send + Sync + 'static {
    fn new(b: Box<Backing>) -> Self;
    fn backing(&self) -> &Backing;
}
macro_rules! flavor {
    ($name:ident) => {
        struct $name(Box<Backing>);
        impl Flavor for $name {
            fn new(b: Box<Backing>) -> Self {
                Self(b)
            }
            fn backing(&self) -> &Backing {
                &self.0
            }
        }
    };
}
flavor!(Left);
flavor!(Right);
flavor!(Other);
struct State {
    table: ResourceTable,
    trace: Arc<Mutex<Trace>>,
}
#[derive(
    wasmtime::component::ComponentType, wasmtime::component::Lift, wasmtime::component::Lower,
)]
#[component(record)]
struct Parcel {
    left: (Resource<Left>, Resource<Left>),
    right: Resource<Right>,
    other: Resource<Other>,
    info: (u64, String),
}
fn read<M: Flavor>(
    context: StoreContextMut<'_, State>,
    owner: Resource<M>,
) -> wasmtime::Result<(u64,)> {
    assert!(!owner.owned());
    let b = context.data().table.get(&owner)?.backing();
    let mut t = context.data().trace.lock().unwrap();
    assert_eq!(t.live[&b.id], (b.value, b as *const Backing as usize));
    t.reads.push(b.id);
    Ok((b.value,))
}
fn resource<M: Flavor>(linker: &mut Linker<State>, provider: &str, name: &str) {
    linker
        .instance(provider)
        .unwrap()
        .resource(
            name,
            ResourceType::host::<M>(),
            |mut context: StoreContextMut<'_, State>, rep| {
                let id = context
                    .data()
                    .table
                    .get(&Resource::<M>::new_borrow(rep))?
                    .backing()
                    .id;
                context
                    .data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(id);
                drop(
                    context
                        .data_mut()
                        .table
                        .delete(Resource::<M>::new_own(rep))?,
                );
                Ok(())
            },
        )
        .unwrap();
}
fn linker(engine: &Engine) -> Linker<State> {
    let mut linker = Linker::new(engine);
    resource::<Left>(&mut linker, LEFT, "counter");
    resource::<Other>(&mut linker, LEFT, "other");
    resource::<Right>(&mut linker, RIGHT, "counter");
    linker
        .instance(LEFT)
        .unwrap()
        .func_wrap(
            "read",
            |c: StoreContextMut<'_, State>, (r,): (Resource<Left>,)| read(c, r),
        )
        .unwrap();
    linker
        .instance(LEFT)
        .unwrap()
        .func_wrap(
            "read-other",
            |c: StoreContextMut<'_, State>, (r,): (Resource<Other>,)| read(c, r),
        )
        .unwrap();
    linker
        .instance(RIGHT)
        .unwrap()
        .func_wrap(
            "read",
            |c: StoreContextMut<'_, State>, (r,): (Resource<Right>,)| read(c, r),
        )
        .unwrap();
    linker
        .instance(LEFT)
        .unwrap()
        .func_wrap(
            "take",
            |c: StoreContextMut<'_, State>,
             (owners, info): ((Resource<Left>, Resource<Left>), (u64, bool))| {
                assert_eq!(info, (10, true));
                assert!(owners.0.owned() && owners.1.owned());
                let (a, b) = (
                    c.data().table.get(&owners.0)?.backing(),
                    c.data().table.get(&owners.1)?.backing(),
                );
                assert_eq!((a.id, b.id), (1, 2));
                c.data().trace.lock().unwrap().takes.push((a.id, b.id));
                Ok((owners,))
            },
        )
        .unwrap();
    linker
}
fn owner<M: Flavor>(store: &mut Store<State>, id: u32, value: u64) -> Resource<M> {
    let backing = Box::new(Backing {
        id,
        value,
        trace: store.data().trace.clone(),
    });
    assert!(
        store
            .data()
            .trace
            .lock()
            .unwrap()
            .live
            .insert(id, (value, (&*backing as *const Backing) as usize))
            .is_none()
    );
    store.data_mut().table.push(M::new(backing)).unwrap()
}
fn check<M: Flavor>(
    store: &Store<State>,
    resource: &Resource<M>,
    id: u32,
    expected: &BTreeMap<u32, (u64, usize)>,
) {
    let b = store.data().table.get(resource).unwrap().backing();
    assert_eq!(b.id, id);
    assert_eq!((b.value, b as *const Backing as usize), expected[&id]);
}
#[test]
fn standalone_named_interface_preserves_contexts_and_rejects_partial_argument_moves() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("app.sus");
    let wit = temp.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let options = AotOptions {
        imports: [
            (LEFT, "read", "left", "read"),
            (LEFT, "read-other", "left", "read-other"),
            (LEFT, "take", "left", "take"),
            (RIGHT, "read", "right", "read"),
        ]
        .into_iter()
        .map(|(p, f, n, v)| (format!("{p}#{f}"), Symbol::namespaced(n, v)))
        .collect(),
        exports: [
            ("entry#run".into(), Symbol::namespaced("app", "run")),
            ("entry#stale".into(), Symbol::namespaced("app", "stale")),
        ]
        .into(),
        ..Default::default()
    };
    assert!(options.async_imports.is_empty());
    println!(
        "public-file-aot standalone-contexts compiler-source-sha256={} async-imports=0 named-export=entry nominal-native-types=3",
        suss_compile::compiler_source_sha256()
    );
    let mut resolved = wit_parser::Resolve::default();
    let (package, _) = resolved.push_path(&wit).unwrap();
    let world = resolved.select_world(&[package], Some("api")).unwrap();
    let expected_exports = resolved.worlds[world]
        .exports
        .keys()
        .map(|key| match key {
            wit_parser::WorldKey::Name(name) => name.clone(),
            wit_parser::WorldKey::Interface(id) => resolved.id_of(*id).unwrap(),
        })
        .collect::<Vec<_>>();
    println!("standalone-contexts upstream-resolved-exports={expected_exports:?}");
    let original = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&original)
        .unwrap();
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
        artifact(&format!("standalone-contexts-observed-{observe}"), &bytes);
        let component = Component::new(&engine, &bytes).unwrap();
        assert_eq!(
            component
                .component_type()
                .imports(&engine)
                .map(|(n, _)| n)
                .collect::<Vec<_>>(),
            [LEFT, RIGHT]
        );
        if !observe {
            assert_eq!(
                component
                    .component_type()
                    .exports(&engine)
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                expected_exports
            );
        }
        let trace = Arc::new(Mutex::new(Trace::default()));
        let mut store = Store::new(
            &engine,
            State {
                table: ResourceTable::new(),
                trace: trace.clone(),
            },
        );
        store.set_fuel(100_000_000).unwrap();
        let instance = drive(linker(&engine).instantiate_async(&mut store, &component)).unwrap();
        let entry = instance
            .get_export_index(&mut store, None, "entry")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&entry), "run")
            .unwrap();
        let run = instance
            .get_typed_func::<(Parcel,), (Parcel,)>(&mut store, index)
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&entry), "stale")
            .unwrap();
        let stale = instance
            .get_typed_func::<(), (bool,)>(&mut store, index)
            .unwrap();
        for scope in 0..16usize {
            store.set_fuel(100_000_000).unwrap();
            assert!(store.data().table.is_empty());
            *trace.lock().unwrap() = Trace::default();
            let a = [u64::MAX, 1 << 63, 9_007_199_254_740_993, 0, 73][scope % 5];
            let b = [
                u64::MAX - 17,
                (1 << 63) + 11,
                9_007_199_254_740_995,
                1,
                88,
                1024,
                57,
            ][scope % 7];
            let info = (a.wrapping_add(17), format!("context-λ𝄞-{scope}"));
            let packet = Parcel {
                left: (owner(&mut store, 1, a), owner(&mut store, 2, b)),
                right: owner(&mut store, 3, a ^ b),
                other: owner(&mut store, 4, b.wrapping_add(19)),
                info: info.clone(),
            };
            let expected = trace.lock().unwrap().live.clone();
            let packet = match drive(run.call_async(&mut store, (packet,))) {
                Ok((packet,)) => packet,
                Err(error) => {
                    drop(store);
                    panic!(
                        "standalone contexts failed Store consumed before Rust trace={:?}; error={error:#}",
                        trace.lock().unwrap()
                    );
                }
            };
            assert_eq!(packet.info, info);
            assert!(drive(stale.call_async(&mut store, ())).unwrap().0);
            check(&store, &packet.left.0, 1, &expected);
            check(&store, &packet.left.1, 2, &expected);
            check(&store, &packet.right, 3, &expected);
            check(&store, &packet.other, 4, &expected);
            {
                let t = trace.lock().unwrap();
                assert_eq!(t.live, expected);
                assert_eq!(t.reads, [1, 2, 3, 4]);
                assert_eq!(t.takes, [(1, 2)]);
                assert!(t.drops.is_empty());
            }
            let returned = [
                packet.left.0.rep(),
                packet.left.1.rep(),
                packet.right.rep(),
                packet.other.rep(),
            ];
            assert!(returned.into_iter().all(|rep| rep <= 3));
            drop(store.data_mut().table.delete(packet.left.0).unwrap());
            drop(store.data_mut().table.delete(packet.left.1).unwrap());
            drop(store.data_mut().table.delete(packet.right).unwrap());
            drop(store.data_mut().table.delete(packet.other).unwrap());
            store.gc(None).unwrap();
            assert!(store.data().table.is_empty());
            let t = trace.lock().unwrap();
            assert!(t.live.is_empty());
            assert_eq!(t.drops, [1, 2, 3, 4]);
            drop(t);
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
                // Only entry#run is async; entry#stale uses the synchronous adapter.
                for name in ["async-retirement-stats"] {
                    let f = instance
                        .get_typed_func::<(), (u32,)>(&mut store, name)
                        .unwrap();
                    assert_eq!(drive(f.call_async(&mut store, ())).unwrap().0, 0, "{name}");
                }
            }
        }
        println!(
            "standalone-contexts observed={observe} scopes=16 named-interface=true canonical-aliases=true exact-wide-unicode-physical=true pre-transfer-rejections=9 moved-alias-rejections=4 stale-export-aliases=4 native-take=16 caller-drops=64 zero-healthy-roots-if-observed=true native-slots<=4"
        );
    }
}

#[path = "standalone_owned_authority.rs"]
mod authority;
#[path = "standalone_owned_results.rs"]
mod results;
