use suss_cli::portable_session::RuntimeNumber;
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[path = "support/clojure_corrections.rs"]
mod clojure_corrections;

#[test]
fn murmur_hash_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/murmur-hash-cases.json"),
            None,
            &mut session,
        );
    }
}

fn murmur_number(session: &mut Session, source: &str) -> f64 {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |store, value| {
            // Every threading and hash result here is integral: a long.
            match suss_cli::portable_session::runtime_number(store, &value)? {
                Some(RuntimeNumber::Long(value)) => Ok(value as f64),
                other => panic!("long result, got {other:?}"),
            }
        })
        .unwrap()
}

#[test]
fn threading_invalid_bindings_and_arities_recover_without_publication() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    for body in [
        "(->)",
        "(as-> 1)",
        "(as-> 1 :x 2)",
        "(as-> 1 foo/x 2)",
        "(as-> 1 & 2)",
        "(-> 1 ())",
        "(zero?)",
        "(zero? 1 2)",
        "(as-> 1 x (recur x))",
    ] {
        let source = format!("(do (def murmur_unpublished 7) {body})");
        let SessionError::Compile(error) = session.eval(&source).unwrap_err() else {
            panic!("expected compile error: {source}");
        };
        assert!(error.span.start < error.span.end && error.span.end <= source.len());
        assert!(session.eval("murmur_unpublished").is_err());
        assert_eq!(murmur_number(&mut session, "(as-> 3 x (+ x 7))"), 10.0);
    }
}

#[test]
fn threading_aliases_exclusions_and_phase_are_explicit() {
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    let mut session = Session::new().unwrap();
    session
        .eval("(ns murmur.alias (:require [cljs.core :as c]))")
        .unwrap();
    assert_eq!(
        murmur_number(&mut session, "(c/-> 3 (* 5) (bit-or 2))"),
        15.0
    );
    assert_eq!(
        murmur_number(&mut session, "(c/as-> 3 n (* n 5) (bit-or n 2))"),
        15.0
    );
    session.eval("(ns murmur.excluded (:refer-clojure :exclude [-> as-> zero?])) (def -> (fn [x] (+ x 100))) (def as-> (fn [x y] (+ x y))) (def zero? (fn [x] (+ x 7)))").unwrap();
    assert_eq!(murmur_number(&mut session, "(-> 3)"), 103.0);
    assert_eq!(murmur_number(&mut session, "(as-> 3 4)"), 7.0);
    assert_eq!(murmur_number(&mut session, "(zero? 3)"), 10.0);
    assert_eq!(
        murmur_number(&mut session, "(cljs.core/-> 3 (* 5))"),
        15.0
    );
    for phase in [Phase::Runtime, Phase::Macro] {
        for source in ["(-> 3 (bit-or 4))", "(as-> 3 n (bit-or n 4))", "(zero? 0)"] {
            let fragment = prepare_fragment(source, &Environment::default(), phase).unwrap();
            suss_compile::runtime_abi::verify_artifact(
                &fragment.wasm,
                &suss_compile::runtime_abi::Manifest::default(),
            )
            .unwrap();
        }
    }
}

#[test]
fn retained_murmur_functions_observe_live_globals_and_old_values_survive_gc() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session
        .eval("(def saved_murmur m3-mix-K1) (def saved_zero zero?)")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(
        murmur_number(
            &mut session,
            "(with-redefs [cljs.core/int-rotate-left (fn [x n] 71)] (saved_murmur 7))"
        ),
        // imul is inline in core (#336); the redefined live global still
        // feeds its last multiplication.
        -1568678971.0
    );
    let expected = murmur_number(&mut session, "(m3-mix-K1 7)");
    session
        .eval("(def cljs.core/m3-mix-K1 (fn [x] 99))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(murmur_number(&mut session, "(saved_murmur 7)"), expected);
    assert_eq!(murmur_number(&mut session, "(m3-mix-K1 7)"), 99.0);
    assert!(session.eval("(saved_murmur)").is_err());
    assert_eq!(murmur_number(&mut session, "(as-> 3 n (+ n 7))"), 10.0);
}

#[test]
fn threading_expansion_limits_are_located_atomic_and_recover() {
    let mut session = Session::new().unwrap();
    for (body, expected) in [
        (format!("(-> 1 {})", "(+ 1) ".repeat(256)), 257.0),
        (format!("(as-> 1 n {})", "(+ n 1) ".repeat(255)), 256.0),
        (format!("(-> (-> 1 {}) {})", "(+ 1) ".repeat(40), "(+ 1) ".repeat(40)), 81.0),
    ] {
        let source = format!("(do (def threading_limit_unpublished 7) {body})");
        assert_eq!(murmur_number(&mut session, &source), expected);
        // The formerly rejected fragment now succeeds, including its definition.
        assert_eq!(murmur_number(&mut session, "threading_limit_unpublished"), 7.0);
        assert_eq!(murmur_number(&mut session, "(as-> 7 n (+ n 3))"), 10.0);
    }
    session.eval("(def finite-thread-order 0) (def finite-thread-step (fn [x marker] (do (if (== marker (+ finite-thread-order 1)) (set! finite-thread-order marker) (throw 91)) (+ x 1))))").unwrap();
    let steps = |start, count, threaded: bool| (start..start + count)
        .map(|step| if threaded { format!("(finite-thread-step {step})") }
             else { format!("(finite-thread-step n {step})") })
        .collect::<Vec<_>>().join(" ");
    for (source, expected, count) in [
        (format!("(-> 1 {})", steps(1, 256, true)), 257.0, 256.0),
        (format!("(as-> 1 n {})", steps(1, 255, false)), 256.0, 255.0),
        (format!("(-> (-> 1 {}) {})", steps(1, 40, true), steps(41, 40, true)), 81.0, 80.0),
    ] {
        session.eval("(set! finite-thread-order 0)").unwrap();
        assert_eq!(murmur_number(&mut session, &source), expected);
        assert_eq!(murmur_number(&mut session, "finite-thread-order"), count);
    }
    // Sequential as-> keeps its argument boundary; modest threading executes.
    assert_eq!(
        murmur_number(&mut session, &format!("(-> 1 {})", "(+ 1) ".repeat(16))),
        17.0
    );
    assert_eq!(
        murmur_number(&mut session, &format!("(-> (-> 1 {}) {})", "(+ 1) ".repeat(16), "(+ 1) ".repeat(16))),
        33.0
    );
    assert_eq!(
        murmur_number(&mut session, &format!("{}1{}", "(+ 1 ".repeat(40), ")".repeat(40))),
        41.0
    );
    assert_eq!(
        murmur_number(&mut session, &format!("(as-> 1 n {})", "(+ n 1) ".repeat(254))),
        255.0
    );
}
