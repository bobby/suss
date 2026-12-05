#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;

#[test]
fn compiled_macro_transient_hash_map_omitted_lookup_preserves_undefined() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval_privileged("(def lookup-map (transient (assoc (PersistentHashMap. nil 0 nil false nil nil) 1 101)))").unwrap();
        let present = session.eval("(get lookup-map 1)").unwrap();
        session
            .inspect(&present, |store, value| {
                assert_eq!(
                    suss_compile::portable_session::runtime_number(store, &value).unwrap(),
                    Some(suss_compile::portable_session::RuntimeNumber::Long(101))
                );
                Ok(())
            })
            .unwrap();
        let missing = session.eval("(get lookup-map 2)").unwrap();
        session
            .inspect(&missing, |mut store, value| {
                assert_eq!(
                    suss_cli::portable_session::sentinel_tag(&mut store, &value)
                        .unwrap()
                        .unwrap(),
                    6
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn compiled_macro_transient_hash_map_rejects_lookup_after_persistence() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval_privileged("(def lookup-map (transient (assoc (PersistentHashMap. nil 0 nil false nil nil) 1 101))) (def captured-lookup (fn [k] (get lookup-map k))) (def saved-map (persistent! lookup-map)) (def seen (object-array 2))").unwrap();
        session.collect().unwrap();
        for source in [
            "(get lookup-map 1)",
            "(get lookup-map 2)",
            "(get lookup-map nil)",
            "(get lookup-map 1 909)",
            "(get lookup-map 2 909)",
            "(get lookup-map nil 909)",
            "(lookup-map 1)",
            "(lookup-map 2 909)",
            "(captured-lookup 1)",
            "(get lookup-map (do (aset seen 0 1) 1) (do (aset seen 1 2) 909))",
        ] {
            assert!(
                matches!(
                    session.eval(source),
                    Err(suss_cli::portable_session::SessionError::Language(_))
                ),
                "{source} must reject a persisted transient"
            );
        }
        let bridge = suss_cli::portable_macro_data::FormBridge::new(&mut session).unwrap();
        let value = session
            .eval("[(get saved-map 1) (alength seen) (aget seen 0) (aget seen 1)]")
            .unwrap();
        let decoded = bridge.read(&mut session, &value, 0..1).unwrap();
        let suss_reader::forms::Kind::Vector(items) = decoded.into_parts().2 else {
            panic!("Vector result")
        };
        for (item, expected) in items.iter().zip([101, 2, 1, 2]) {
            assert!(matches!(&item.kind, suss_reader::forms::Kind::Long(n) if *n == expected));
        }
        assert_eq!(items.len(), 4);
    }
}

/// Transient hash map lookups behave as JVM Clojure's in both phases (#597).
#[test]
fn compiled_macro_transient_hash_map_lookup_matches_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/hamt-lookup-cases.json"), None, &mut session);
    }
}
