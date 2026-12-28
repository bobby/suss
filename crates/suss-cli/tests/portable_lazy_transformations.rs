//! Lazy map and filter: the corpus against JVM Clojure, and retention across GC.
use suss_compile::portable_session::gc::*;
use serde_json::{json, Value};
use suss_cli::{portable_macro_data::FormBridge, portable_session::Session};
use suss_reader::forms::{Form, Kind};
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

const FIXTURE: &str = include_str!("../../../tests/oracle/fixtures/lazy-transformations-probe.sus");

// Decode actual canonical storage through the existing bounded FormBridge,
// without guest equality or printing. Unknown result kinds fail, never wildcard.
fn tagged(form: &Form) -> Value {
    assert!(form.metadata.is_empty(), "unexpected observation metadata");
    match &form.kind {
        Kind::Long(n) => json!({"tag":"long", "value":n}),
        Kind::Number(n) => json!({"tag":"f64", "bits":format!("{:016x}", n.to_bits())}),
        Kind::Nil => json!({"tag":"nil"}),
        Kind::Bool(v) => json!({"tag":"bool", "value":v}),
        Kind::Vector(items) => {
            json!({"tag":"vector", "items":items.iter().map(tagged).collect::<Vec<_>>()})
        }
        other => panic!("unsupported actual observation kind: {other:?}"),
    }
}
fn observe(session: &mut Session, bridge: &FormBridge, source: &str) -> Value {
    let value = session
        .eval(source)
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    session.collect().unwrap();
    tagged(&bridge.read(session, &value, 0..source.len()).unwrap())
}
#[test]
fn lazy_transformations_match_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/lazy-transformation-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/lazy-transformation.cljc")),
            &mut session,
        );
    }
}

#[test]
fn unforced_transformations_keep_callbacks_and_captures_across_gc_and_fragments() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(FIXTURE).unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.eval("(def retained-map (let [capture [10]] (map (fn [x] (def lazy-map-count (inc lazy-map-count)) (+ x (nth capture 0))) (list 1 2)))) (def retained-filter (let [capture [2]] (filter (fn [x] (def lazy-filter-count (inc lazy-filter-count)) (>= x (nth capture 0))) (list 1 2 3))))").unwrap();
        session.collect().unwrap();
        assert_eq!(
            observe(&mut session, &bridge, "[lazy-map-count lazy-filter-count]"),
            json!({"tag":"vector", "items":[
                {"tag":"long", "value":0},
                {"tag":"long", "value":0}]}),
        );
        assert_eq!(
            observe(
                &mut session,
                &bridge,
                "[(first retained-map) (first retained-filter) lazy-map-count lazy-filter-count]"
            ),
            json!({"tag":"vector", "items":[
                {"tag":"long", "value":11},
                {"tag":"long", "value":2},
                {"tag":"long", "value":1},
                {"tag":"long", "value":2}]}),
        );
        session.collect().unwrap();
        assert_eq!(
            observe(
                &mut session,
                &bridge,
                "[(nth retained-map 1) (nth retained-filter 1) lazy-map-count lazy-filter-count]"
            ),
            json!({"tag":"vector", "items":[
                {"tag":"long", "value":12},
                {"tag":"long", "value":3},
                {"tag":"long", "value":2},
                {"tag":"long", "value":3}]}),
        );
        // Demanding cached heads after realizing tails must not rerun either callback.
        assert_eq!(
            observe(
                &mut session,
                &bridge,
                "[(first retained-map) (first retained-filter) lazy-map-count lazy-filter-count]"
            ),
            json!({"tag":"vector", "items":[
                {"tag":"long", "value":11},
                {"tag":"long", "value":2},
                {"tag":"long", "value":2},
                {"tag":"long", "value":3}]}),
        );
    }
}

#[test]
fn unforced_transformations_survive_with_only_host_handles() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(FIXTURE).unwrap();
        let mapped = session.eval("(let [capture [10]] (map (fn [x] (def lazy-map-count (inc lazy-map-count)) (+ x (nth capture 0))) (list 1 2)))").unwrap();
        let filtered = session.eval("(let [capture [2]] (filter (fn [x] (def lazy-filter-count (inc lazy-filter-count)) (>= x (nth capture 0))) (list 1 2 3)))").unwrap();
        session.collect().unwrap();
        let project = session.eval("(fn [coll] (into [] coll))").unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        for (handle, values) in [
            (&mapped, [11, 12]),
            (&filtered, [2, 3]),
        ] {
            let result = session.invoke(&project, &[handle]).unwrap();
            session.collect().unwrap();
            assert_eq!(
                tagged(&bridge.read(&mut session, &result, 0..0).unwrap()),
                json!({"tag":"vector", "items":[
                    {"tag":"long", "value":values[0]},
                    {"tag":"long", "value":values[1]}]})
            );
        }
        assert_eq!(
            observe(&mut session, &bridge, "[lazy-map-count lazy-filter-count]"),
            json!({"tag":"vector", "items":[
                {"tag":"long", "value":2},
                {"tag":"long", "value":3}]})
        );
    }
}

#[test]
fn handed_chunk_preserves_actual_backing_array_identity_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        // Chunk storage is private to suss.core; this host probe is privileged.
        let storage = session.eval_privileged("(let [buffer (cljs.core/chunk-buffer 2) backing (.-buf buffer)] (cljs.core/chunk-append buffer nil) (cljs.core/chunk-append buffer false) (array backing (cljs.core/chunk buffer)))").unwrap();
        session.collect().unwrap();
        session
            .inspect(&storage, |mut store, value| {
                let outer = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                // The outer array is an object array (#425): {storage, uid}.
                assert_eq!(outer.fields(&mut store)?.count(), 2, "object array");
                let items = outer
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                assert_eq!(items.len(&store)?, 2);
                let backing = items
                    .rooted_get(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .validate_rooted()?.as_eqref(&store)?
                    .unwrap().to_rooted(&mut store)?;
                let chunk = items
                    .rooted_get(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap();
                assert_eq!(
                    chunk.fields(&mut store)?.count(),
                    4,
                    "canonical nominal object"
                );
                let chunk_fields = chunk
                    .rooted_field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                assert_eq!(
                    chunk_fields.len(&store)?,
                    3,
                    "complete ArrayChunk arr/off/end fields"
                );
                let handed_backing = chunk_fields
                    .rooted_get(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .validate_rooted()?.as_eqref(&store)?
                    .unwrap().to_rooted(&mut store)?;
                assert!(wasmtime::Rooted::ref_eq(&store, &backing, &handed_backing)?);
                Ok(())
            })
            .unwrap();
    }
}
