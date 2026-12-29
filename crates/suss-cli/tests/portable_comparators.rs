//! compare against JVM Clojure (#597), plus Suss's own fn->comparator:
//! numeric results, error layout and a retained capture.
use suss_compile::portable_session::gc::*;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::{Session, SessionError, SessionValue};

/// An exact runtime number: a long, or a double by its bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Number {
    Long(i64),
    Double(u64),
}
/// The expected number for `value`: integral values are longs, as in Clojure.
fn num(value: f64) -> Number {
    if value.is_finite()
        && value.fract() == 0.0
        && !(value == 0.0 && value.is_sign_negative())
        && value.abs() < 9_223_372_036_854_775_808.0
    {
        Number::Long(value as i64)
    } else {
        Number::Double(value.to_bits())
    }
}
fn exact_number(store: impl wasmtime::AsContextMut, value: &wasmtime::Val) -> wasmtime::Result<Number> {
    Ok(
        match suss_compile::portable_session::runtime_number(store, value)?
            .expect("expected a runtime number")
        {
            suss_compile::portable_session::RuntimeNumber::Long(value) => Number::Long(value),
            suss_compile::portable_session::RuntimeNumber::Double(value) => {
                Number::Double(value.to_bits())
            }
        },
    )
}
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/comparator.cljc");
fn sessions() -> [Session; 2] {
    [Session::new_repl().unwrap(), Session::new_macro().unwrap()]
}
fn bits(session: &mut Session, value: &SessionValue) -> Number {
    session
        .inspect(value, |mut store, value| exact_number(&mut store, &value))
        .unwrap()
}
/// compare on nil, numbers, strings, booleans, vectors, Comparable types and
/// incomparable values, and sort with a comparator fn, as JVM Clojure in
/// both phases (#597).
#[test]
fn compare_matches_jvm_clojure_in_both_phases_after_gc() {
    for mut session in sessions() {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/comparator-cases.json"), Some(PRELUDE), &mut session);
    }
}
#[test]
fn comparator_numeric_return_bits_errors_and_retained_capture_after_gc() {
    for mut session in sessions() {
        session.set_operation_fuel(100_000_000);
        for (source, expected) in [
            (
                "((fn->comparator (fn [_ _] -0.0)) 2 3)",
                num(-0.0),
            ),
            (
                "((fn->comparator (fn [_ _] ##Inf)) 2 3)",
                num(f64::INFINITY),
            ),
            (
                "((fn->comparator (fn [_ _] ##-Inf)) 2 3)",
                num(f64::NEG_INFINITY),
            ),
        ] {
            let value = session.eval(source).unwrap();
            session.collect().unwrap();
            assert_eq!(bits(&mut session, &value), expected, "{source}");
        }
        let value = session
            .eval("((fn->comparator (fn [_ _] ##NaN)) 2 3)")
            .unwrap();
        session.collect().unwrap();
        let Number::Double(nan) = bits(&mut session, &value) else {
            panic!("a NaN double")
        };
        assert!(f64::from_bits(nan).is_nan());
        for (source, message) in [
            ("(compare 1 \"x\")", "Cannot compare values: java.lang.Long and java.lang.String"),
            ("(compare false 0)", "Cannot compare values: java.lang.Boolean and java.lang.Long"),
            ("(compare [1 2] \"x\")", "Cannot compare values: suss.core.PersistentVector and java.lang.String"),
        ] {
            let Err(SessionError::Language(payload)) = session.eval(source) else {
                panic!("language Error required: {source}")
            };
            session.collect().unwrap();
            session
                .inspect(&payload, |mut store, value| {
                    let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                    let fields = object.rooted_fields(&mut store)?;
                    assert_eq!(fields.len(), 5, "Exception layout");
                    let descriptor = fields[0]
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_struct(&mut store)?
                        .unwrap();
                    assert_eq!(
                        descriptor.rooted_field(&mut store, 0)?.unwrap_i64(),
                        7,
                        "Error descriptor"
                    );
                    let text = fields[1]
                        .unwrap_anyref()
                        .unwrap()
                        .rooted_array(&mut store)?
                        .unwrap();
                    let units = text
                        .elems(&mut store)?
                        .map(|v| v.unwrap_i32() as u16)
                        .collect::<Vec<_>>();
                    assert_eq!(units, message.encode_utf16().collect::<Vec<_>>());
                    Ok(())
                })
                .unwrap();
            let value = session.eval("(compare 2 3)").unwrap();
            assert_eq!(bits(&mut session, &value), num(-1.0));
        }
        session.eval("(def captured-cmp (let [v [17 23]] (fn->comparator (fn [x y] (- (+ (nth v 1) x) y)))))").unwrap();
        session.collect().unwrap();
        session.eval("(def saved-cmp captured-cmp)").unwrap();
        session.eval("(def captured-cmp nil)").unwrap();
        session.collect().unwrap();
        let value = session.eval("(saved-cmp 2 3)").unwrap();
        session.collect().unwrap();
        assert_eq!(bits(&mut session, &value), num(22.0));
    }
}
