//! Complete source helper group; authored UNCOMPILED/UNEXECUTED until bootstrap
//! regeneration and the exclusive Cargo lane. This does not certify reify.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;


/// The record helpers behave as JVM Clojure's in both phases (#597).
#[test]
fn complete_record_helpers_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/record-helper-cases.json"), None, &mut session);
    }
}

#[test]
fn fnil_sole_host_handle_keeps_callback_captures_and_defaults_across_gc() {
    use suss_cli::portable_macro_data::FormBridge;
    use suss_reader::forms::Kind;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        let callable = session.eval("(let [captured [17 23]] (fnil (fn [a & more] [(get captured 1) a (count more)]) false))").unwrap();
        session.collect().unwrap();
        let nil = session.eval("nil").unwrap();
        let nine = session.eval("9").unwrap();
        for extra in [false, true, false] {
            let args = if extra { vec![&nil, &nine] } else { vec![&nil] };
            let result = session.invoke(&callable, &args).unwrap();
            session.collect().unwrap();
            let bridge = FormBridge::new(&mut session).unwrap();
            let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
            let Kind::Vector(items) = decoded.into_parts().2 else {
                panic!("source vector result")
            };
            assert_eq!(items.len(), 3);
            assert!(
                matches!(&items[0].kind, Kind::Long(23)),
                "captured payload"
            );
            assert!(
                matches!(&items[1].kind, Kind::Bool(false)),
                "false default is retained"
            );
            let Kind::Long(count) = &items[2].kind else {
                panic!("variadic count")
            };
            assert_eq!(*count, i64::from(extra));
        }
    }
}


// Host comparisons use decoded values and binary64 bits, never guest equality.

/// The record helpers' raw values and traces print as JVM Clojure's in both
/// phases (#597).
#[test]
fn record_helper_raw_values_and_traces_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/record-helper-raw-cases.json"), None, &mut session);
    }
}
