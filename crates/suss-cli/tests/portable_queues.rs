//! Persistent queues: FIFO, metadata and equality against JVM Clojure, plus
//! Suss's own storage sharing and iterator.
use suss_compile::portable_session::gc::*;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_compile::portable_session::sentinel_tag;
use suss_cli::portable_session::RuntimeNumber::Long;
use suss_cli::portable_session::{Session, runtime_number};

const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/queue.cljc");

/// Queues behave as JVM Clojure's in both phases (#597).
#[test]
fn persistent_queues_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/queue-cases.json"), Some(PRELUDE), &mut session);
    }
}

#[test]
fn queue_versions_share_front_and_rear_storage_and_sole_handle_survives_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(PRELUDE).unwrap();
        let original = session.eval("q3").unwrap();
        let storage = session
            .eval("(array q3 qm (clone qm) (conj q3 4))")
            .unwrap();
        session.collect().unwrap();
        session
            .inspect(&storage, |mut store, value| {
                // An object array (#425): {storage, uid}, its storage the values.
                let object_array = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                assert_eq!(object_array.fields(&mut store)?.count(), 2);
                let versions = object_array
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                assert_eq!(versions.len(&store)?, 4);
                let mut fronts = Vec::new();
                let mut rears = Vec::new();
                let mut descriptors = Vec::new();
                for (index, count) in [3, 3, 3, 4].into_iter().enumerate() {
                    let queue = versions
                        .rooted_get(&mut store, index as u32)?
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_struct(&mut store)?
                        .unwrap();
                    assert_eq!(
                        queue.fields(&mut store)?.count(),
                        4,
                        "nominal object layout"
                    );
                    descriptors.push(
                        queue
                            .rooted_field(&mut store, 0)?
                            .unwrap_anyref()
                            .unwrap()
                            .validate_rooted()?.as_eqref(&store)?
                            .unwrap().to_rooted(&mut store)?,
                    );
                    let fields = queue
                        .rooted_field(&mut store, 1)?
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_array(&mut store)?
                        .unwrap();
                    assert_eq!(fields.len(&store)?, 5, "full upstream queue field layout");
                    let number = fields.rooted_get(&mut store, 1)?;
                    assert_eq!(runtime_number(&mut store, &number)?, Some(Long(count)));
                    fronts.push(
                        fields
                            .rooted_get(&mut store, 2)?
                            .unwrap_anyref()
                            .unwrap()
                            .validate_rooted()?.as_eqref(&store)?
                            .unwrap().to_rooted(&mut store)?,
                    );
                    rears.push(
                        fields
                            .rooted_get(&mut store, 3)?
                            .unwrap_anyref()
                            .unwrap()
                            .validate_rooted()?.as_eqref(&store)?
                            .unwrap().to_rooted(&mut store)?,
                    );
                }
                for index in 1..4 {
                    assert!(wasmtime::Rooted::ref_eq(
                        &store,
                        &descriptors[0],
                        &descriptors[index]
                    )?);
                    assert!(wasmtime::Rooted::ref_eq(
                        &store,
                        &fronts[0],
                        &fronts[index]
                    )?);
                }
                for index in 1..3 {
                    assert!(wasmtime::Rooted::ref_eq(&store, &rears[0], &rears[index])?);
                }
                assert!(!wasmtime::Rooted::ref_eq(&store, &rears[0], &rears[3])?);
                Ok(())
            })
            .unwrap();
        drop(storage);
        session.eval("(def q0 nil) (def q1 nil) (def q3 nil) (def qm nil) (def qp nil) (def qr nil) (def qnf nil) (def q65 nil) (def q33 nil)").unwrap();
        session.collect().unwrap();
        let project = session.eval("(fn [q] (into [] q))").unwrap();
        let result = session.invoke(&project, &[&original]).unwrap();
        let bridge = suss_cli::portable_macro_data::FormBridge::new(&mut session).unwrap();
        let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
        let suss_reader::forms::Kind::Vector(items) = decoded.into_parts().2 else {
            panic!("queue projected vector")
        };
        assert_eq!(items.len(), 3);
        for (item, expected) in items.iter().zip([1, 2, 3]) {
            assert_eq!(item.kind, suss_reader::forms::Kind::Long(expected));
        }
    }
}

#[test]
fn queue_iterator_preserves_mutation_exhaustion_and_returned_error_contract() {
    use suss_cli::portable_session::{SessionError, SessionValue};
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(PRELUDE).unwrap();
        session.eval("(def qi (-iterator q3))").unwrap();
        // Queue storage is private to suss.core; this structural probe is privileged.
        let first_identity = session
            .eval_privileged("(identical? (.hasNext qi) (.-front q3))")
            .unwrap();
        session.collect().unwrap();
        assert_eq!(
            session
                .inspect(&first_identity, |mut store, value| Ok(sentinel_tag(&mut store, &value)?.unwrap()))
                .unwrap(),
            4
        );
        for expected in [1, 2, 3] {
            let available = session.eval("(boolean (.hasNext qi))").unwrap();
            session.collect().unwrap();
            assert_eq!(
                session
                    .inspect(&available, |mut store, value| Ok(sentinel_tag(&mut store, &value)?.unwrap()))
                    .unwrap(),
                4
            );
            let item = session.eval("(.next qi)").unwrap();
            session.collect().unwrap();
            let number = session
                .inspect(&item, |store, value| runtime_number(store, &value))
                .unwrap();
            assert_eq!(number, Some(Long(expected)));
        }
        let exhausted = session.eval("(.hasNext qi)").unwrap();
        session.collect().unwrap();
        assert_eq!(
            session
                .inspect(&exhausted, |mut store, value| Ok(sentinel_tag(&mut store, &value)?.unwrap()))
                .unwrap(),
            2
        );
        fn error(session: &mut Session, payload: &SessionValue, expected: &str) {
            session.collect().unwrap();
            let (descriptor, message) = session
                .inspect(payload, |mut store, value| {
                    let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                    let class = object
                        .rooted_field(&mut store, 0)?
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_struct(&mut store)?
                        .unwrap();
                    let descriptor = class.rooted_field(&mut store, 0)?.unwrap_i64();
                    let text = object
                        .rooted_field(&mut store, 1)?
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_array(&mut store)?
                        .unwrap();
                    let units = text
                        .elems(&mut store)?
                        .map(|v| v.unwrap_i32() as u16)
                        .collect::<Vec<_>>();
                    Ok((descriptor, units))
                })
                .unwrap();
            assert_eq!(descriptor, 7);
            assert_eq!(message, expected.encode_utf16().collect::<Vec<_>>());
        }
        let SessionError::Language(payload) = session.eval("(.next qi)").unwrap_err() else {
            panic!("iterator exhaustion must throw")
        };
        error(&mut session, &payload, "No such element");
        // Upstream remove returns an Error object rather than throwing it.
        let returned = session.eval("(.remove qi)").unwrap();
        error(&mut session, &returned, "Unsupported operation");
        let old = session.eval("(= (seq q3) [1 2 3])").unwrap();
        assert_eq!(
            session
                .inspect(&old, |mut store, value| Ok(sentinel_tag(&mut store, &value)?.unwrap()))
                .unwrap(),
            4
        );
    }
}
