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

/// Long remainders match JVM Clojure's rem, and double floor/finite match
/// Math/floor and Double/isFinite; the helpers' JavaScript-style coercions are
/// Suss-only (#597). Each case runs in both phases after GC.
#[test]
fn hash_numeric_boundaries_match_jvm_clojure_or_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/hash-numeric-boundaries-cases.json"),
            None,
            &mut session,
        );
    }
}

#[test]
fn numeric_hash_boundaries_keep_effects_typed_errors_and_compile_atomicity() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(def boundary-effects 0)").unwrap();
    for source in [
        "(suss.bootstrap/safe-integer-remainder (array 1) (do (def boundary-effects 17) 3))",
        "(suss.bootstrap/safe-integer-remainder 1.5 3)",
        "(suss.bootstrap/safe-integer-remainder 9007199254740992 3)",
        "(suss.bootstrap/safe-integer-remainder ##NaN 3)",
        "(suss.bootstrap/safe-integer-remainder 3 ##Inf)",
        "(suss.bootstrap/safe-integer-remainder 3 -0.0)",
        "(suss.bootstrap/f64-floor (fn [] 1))",
        "(suss.bootstrap/f64-finite (array 1))",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        session.collect().unwrap();
        assert_eq!(
            eval_number(&mut session, "boundary-effects"),
            num(17.0)
        );
        assert_eq!(
            eval_number(
                &mut session,
                "(suss.bootstrap/safe-integer-remainder -2147483647 2147483647)"
            ),
            // Long operands give a long, as Clojure's rem: no negative zero.
            num(0.0)
        );
    }
    assert_eq!(eval_number(&mut session, "(let [a (array 0)] (suss.bootstrap/safe-integer-remainder (do (aset a 0 17) 19) (do (aset a 0 (+ (aget a 0) 1)) 3)) (aget a 0))"), num(18.0));
    for (name, arity) in [
        ("f64-floor", 1),
        ("f64-sqrt", 1),
        ("f64-nearest", 1),
        ("f64-copy-sign", 2),
        ("f64-finite", 1),
        ("f64-safe-integer", 1),
        ("safe-integer-remainder", 2),
    ] {
        for args in ["", "1 2 3"] {
            let source = format!("(def boundary-ghost 7) (suss.bootstrap/{name} {args})");
            let Err(SessionError::Compile(error)) = session.eval(&source) else {
                panic!("arity {name}/{arity}");
            };
            assert!(error.span.end > error.span.start);
            assert!(matches!(
                session.eval("boundary-ghost"),
                Err(SessionError::Compile(_))
            ));
        }
        assert!(matches!(
            session.eval(&format!("suss.bootstrap/{name}")),
            Err(SessionError::Compile(_))
        ));
    }
}

#[test]
fn numeric_hash_adapters_validate_in_both_compilation_phases() {
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    for phase in [Phase::Runtime, Phase::Macro] {
        for source in [
            "(suss.bootstrap/f64-floor -1.75)",
            "(suss.bootstrap/f64-finite ##NaN)",
            "(suss.bootstrap/f64-safe-integer 9007199254740991)",
            "(suss.bootstrap/safe-integer-remainder -9007199254740991 2147483647)",
        ] {
            let fragment = prepare_fragment(source, &Environment::default(), phase).unwrap();
            suss_compile::runtime_abi::verify_artifact(
                &fragment.wasm,
                &suss_compile::runtime_abi::Manifest::default(),
            )
            .unwrap();
        }
        for source in [
            "(suss.bootstrap/f64-floor)",
            "(suss.bootstrap/f64-finite 1 2)",
            "(suss.bootstrap/f64-safe-integer)",
            "(suss.bootstrap/safe-integer-remainder 1)",
        ] {
            let Err(error) = prepare_fragment(source, &Environment::default(), phase) else {
                panic!("invalid private adapter arity");
            };
            assert!(error.span.end > error.span.start);
        }
    }
}

#[test]
fn numeric_hash_remainder_checks_both_operands_after_source_evaluation() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(def review-effects 0)").unwrap();
    for source in [
        "(suss.bootstrap/safe-integer-remainder 17 1.5)",
        "(suss.bootstrap/safe-integer-remainder 17 9007199254740992)",
        "(suss.bootstrap/safe-integer-remainder 17 ##NaN)",
        "(suss.bootstrap/safe-integer-remainder 17 (array 1))",
        "(suss.bootstrap/safe-integer-remainder 17 0)",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        session.collect().unwrap();
        assert_eq!(
            eval_number(
                &mut session,
                "(suss.bootstrap/safe-integer-remainder -17 -17)"
            ),
            // Long operands give a long, as Clojure's rem: no negative zero.
            num(0.0)
        );
    }
    assert!(matches!(session.eval("(suss.bootstrap/safe-integer-remainder (do (def review-effects 1) 1.5) (do (def review-effects (+ review-effects 10)) 3))"), Err(SessionError::Language(_))));
    assert_eq!(
        eval_number(&mut session, "review-effects"),
        num(11.0)
    );
    session.eval("(def review-effects 0)").unwrap();
    assert!(matches!(
        session.eval(
            "(suss.bootstrap/safe-integer-remainder (throw 17) (do (def review-effects 99) 3))"
        ),
        Err(SessionError::Language(_))
    ));
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "review-effects"),
        num(0.0)
    );
}
