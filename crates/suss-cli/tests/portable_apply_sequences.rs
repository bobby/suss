use suss_cli::portable_session::{Session, SessionValue};
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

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

fn number(session: &mut Session, value: &SessionValue) -> Number {
    session
        .inspect(value, |mut store, value| {
            exact_number(&mut store, &value)
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> Number {
    let value = session.eval(source).unwrap();
    number(session, &value)
}
fn session() -> Session {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
}

#[test]
fn retained_apply_sequences_preserve_spread_and_all_list_star_arities() {
    let mut session = session();
    for source in ["(if (nil? (spread nil)) 1 0)", "(if (= (spread (list [1 2])) '(1 2)) 1 0)", "(if (= (spread (list 1 2 [3 4])) '(1 2 3 4)) 1 0)", "(if (= (list* [1 2]) '(1 2)) 1 0)", "(if (= (list* 1 [2 3]) '(1 2 3)) 1 0)", "(if (= (list* 1 2 [3 4]) '(1 2 3 4)) 1 0)", "(if (= (list* 1 2 3 [4 5]) '(1 2 3 4 5)) 1 0)", "(if (= (list* 1 2 3 4 5 6 [7 8]) '(1 2 3 4 5 6 7 8)) 1 0)"] {
        assert_eq!(eval_number(&mut session, source), num(1.0), "{source}");
    }
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(count (list* 1 2 3 4 [5 6]))"), num(6.0));
}

#[test]
fn retained_bounded_count_keeps_counted_fast_path_and_limits_seq_effects() {
    let mut session = session();
    session.eval("(def steps 0) (deftype CountProbe [remaining] ISeqable (-seq [this] (if (> remaining 0) this nil)) ISeq (-first [_] remaining) (-rest [_] (do (def steps (+ steps 1)) (CountProbe. (- remaining 1)))) INext (-next [_] (do (def steps (+ steps 1)) (if (> remaining 1) (CountProbe. (- remaining 1)) nil))))").unwrap();
    assert_eq!(eval_number(&mut session, "(bounded-count 1 [1 2 3 4])"), num(4.0));
    assert_eq!(eval_number(&mut session, "(bounded-count 2 (CountProbe. 100))"), num(2.0));
    assert_eq!(eval_number(&mut session, "steps"), num(2.0));
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(bounded-count 0 (CountProbe. 100))"), num(0.0));
    assert_eq!(eval_number(&mut session, "steps"), num(2.0));
    assert_eq!(eval_number(&mut session, "(bounded-count 10 (CountProbe. 3))"), num(3.0));
    assert_eq!(eval_number(&mut session, "steps"), num(5.0));
}

#[test]
fn private_definitions_are_callable_only_inside_their_namespace() {
    let mut session = session();
    session.enter_namespace("apply.private").unwrap();
    session.eval("(def ^:private hidden (fn [x] (+ x 1)))").unwrap();
    assert_eq!(eval_number(&mut session, "(hidden 41)"), num(42.0));
    assert_eq!(eval_number(&mut session, "(apply.private/hidden 41)"), num(42.0));
    session.enter_namespace("user").unwrap();
    session.collect().unwrap();
    for source in ["apply.private/hidden", "(apply.private/hidden 42)"] {
        let Err(suss_cli::portable_session::SessionError::Compile(error)) = session.eval(source) else {
            panic!("{source} should be rejected at compile time");
        };
        assert_eq!(error.message, "var: #'apply.private/hidden is not public");
    }
    session.enter_namespace("apply.private").unwrap();
    session.eval("(def ^{:private false} hidden (fn [x] (+ x 2)))").unwrap();
    session.enter_namespace("user").unwrap();
    assert_eq!(eval_number(&mut session, "(apply.private/hidden 40)"), num(42.0));
}

#[test]
fn list_star_and_bounded_count_match_jvm_clojure_and_spread_keeps_its_pinned_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/apply-sequences-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/apply-sequences.cljc")),
            &mut session,
        );
    }
}
