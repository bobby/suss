use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

/// String and symbol hashes, hash-string* against String.hashCode,
/// m3-hash-unencoded-chars against Murmur3.hashUnencodedChars and pos? match
/// JVM Clojure in both phases after GC (#597). The .charCodeAt cases are
/// Suss-only: JVM Clojure has no such method.
#[test]
fn string_hash_matches_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/string-hash-cases.json"),
            None,
            &mut session,
        );
    }
}

fn string_number(session: &mut Session, source: &str) -> i64 {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            match suss_cli::portable_session::runtime_number(&mut store, &value)? {
                Some(suss_cli::portable_session::RuntimeNumber::Long(value)) => Ok(value),
                other => panic!("long result {other:?}"),
            }
        })
        .unwrap()
}

/// Shipped core is direct-linked, so the corpus never reaches the source
/// fallback of m3-hash-unencoded-chars. In a session that evaluates core.sus,
/// a redefined m3-mix-K1 does reach it.
#[test]
fn source_core_m3_hash_falls_back_to_redefined_helpers() {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    assert_eq!(string_number(&mut session, "(m3-hash-unencoded-chars \"ABC\")"), 511702703);
    assert_eq!(
        string_number(
            &mut session,
            "(with-redefs [m3-mix-K1 (fn [k] 0)] \
             (- (m3-hash-unencoded-chars \"ABC\") (m3-fmix (m3-mix-H1 m3-seed 0) 6)))"
        ),
        0
    );
    session.collect().unwrap();
    assert_eq!(string_number(&mut session, "(m3-hash-unencoded-chars \"ABC\")"), 511702703);
}

#[test]
fn string_member_domain_errors_recover_after_gc() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    for source in [
        "(let [f (.-charCodeAt \"A\")] (f 0))",
        "(.charCodeAt \"A\" (fn [] 1))",
        "(let [owner nil] (.charCodeAt owner 0))",
        "(let [owner 123] (.charCodeAt owner 0))",
        "(set! (.-charCodeAt \"A\") (fn [x] 1))",
    ] {
        session.collect().unwrap();
        let result = session.eval(source);
        assert!(matches!(result, Err(SessionError::Language(_))), "{source}: {result:?}");
        assert_eq!(string_number(&mut session, "(.charCodeAt \"AB\" 1)"), 66);
    }
    session
        .eval("(def saved_char_method (.-charCodeAt \"A\"))")
        .unwrap();
    session.collect().unwrap();
    assert!(matches!(
        session.eval("(saved_char_method 0)"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(
        string_number(&mut session, "(.charCodeAt \"\\ud800\" 0)"),
        55296
    );
}

#[test]
fn positive_predicate_compile_errors_are_located_atomic_and_phase_checked() {
    use suss_cli::portable_session::SessionError;
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    let mut session = Session::new().unwrap();
    for body in ["(pos?)", "(pos? 1 2)"] {
        let source = format!("(do (def positive_unpublished 9) {body})");
        let SessionError::Compile(error) = session.eval(&source).unwrap_err() else {
            panic!("{source}");
        };
        assert!(error.span.start < error.span.end && error.span.end <= source.len());
        assert!(session.eval("positive_unpublished").is_err());
    }
    session
        .eval("(ns string.alias (:require [cljs.core :as c]))")
        .unwrap();
    assert_eq!(string_number(&mut session, "(if (c/pos? 1) 7 9)"), 7);
    for phase in [Phase::Runtime, Phase::Macro] {
        let prepared =
            prepare_fragment("(cljs.core/pos? 1)", &Environment::default(), phase).unwrap();
        suss_compile::runtime_abi::verify_artifact(
            &prepared.wasm,
            &suss_compile::runtime_abi::Manifest::default(),
        )
        .unwrap();
    }
    session
        .eval("(ns string.shadow (:refer-clojure :exclude [pos?]))")
        .unwrap();
    assert!(session.eval("(pos? 1)").is_err());
    assert_eq!(
        string_number(&mut session, "(let [pos? (fn [x] 42)] (pos? 1))"),
        42
    );
}
