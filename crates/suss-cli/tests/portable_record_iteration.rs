//! Iterator prerequisites only; these tests do not establish nominal records.
use suss_compile::portable_session::gc::*;
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

/// The oracle prelude; the other tests use its Suss stand-in extension types.
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/record-iteration.cljc");

#[test]
fn not_empty_matches_jvm_clojure_and_record_iterator_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/record-iteration-cases.json"),
            Some(PRELUDE),
            &mut session,
        );
    }
}

#[test]
fn record_iterator_survives_with_only_host_handle_and_mutates_across_fragments() {
    use suss_cli::portable_macro_data::FormBridge;
    use suss_reader::forms::Kind;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session
            .eval(PRELUDE)
            .unwrap();
        // No guest global owns this iterator or its record/fields/extension object.
        let iterator = session
            .eval("(RecordIter. 0 {:a 17 :b 23} 2 [:a :b] (EmptyRecordExtension.))")
            .unwrap();
        session.collect().unwrap();
        let advance = session.eval("(fn [iter] (val (.next iter)))").unwrap();
        for expected in [17_i64, 23] {
            let result = session.invoke(&advance, &[&iterator]).unwrap();
            session.collect().unwrap();
            let bridge = FormBridge::new(&mut session).unwrap();
            let decoded = bridge.read(&mut session, &result, 0..0).unwrap();
            let Kind::Long(actual) = decoded.into_parts().2 else {
                panic!("numeric record field")
            };
            assert_eq!(actual, expected);
        }
        let exhausted = session.eval("(fn [iter] (.hasNext iter))").unwrap();
        let result = session.invoke(&exhausted, &[&iterator]).unwrap();
        session.collect().unwrap();
        session
            .inspect(&result, |mut store, value| {
                let raw = suss_cli::portable_session::sentinel_tag(&mut store, &value)?.expect("Boolean ABI");
                assert_eq!(
                    raw, 2,
                    "iterator exhausted after both independent invocations"
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn record_iterator_remove_throws_unsupported_operation() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session
            .eval(PRELUDE)
            .unwrap();
        let payload = session
            .eval("(try (.remove (RecordIter. 0 {} 0 [] (EmptyRecordExtension.))) nil (catch :default e e))")
            .unwrap();
        session.collect().unwrap();
        let (descriptor, message) = session
            .inspect(&payload, |mut store, value| {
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
        assert_eq!(
            message,
            "Unsupported operation".encode_utf16().collect::<Vec<_>>()
        );
    }
}
