use suss_cli::portable_session::RuntimeNumber;
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn numeric_hash_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/numeric-hash-cases.json"),
            None,
            &mut session,
        );
    }
}

fn numeric_hash_number(session: &mut Session, source: &str) -> f64 {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |store, value| {
            // Every hash result here is integral: a long.
            match suss_cli::portable_session::runtime_number(store, &value)? {
                Some(RuntimeNumber::Long(value)) => Ok(value as f64),
                other => panic!("long result, got {other:?}"),
            }
        })
        .unwrap()
}

#[test]
fn numeric_hash_errors_are_located_atomic_or_typed_and_recover_after_gc() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    for body in [
        "(suss.bootstrap/f64-coerce)",
        "(suss.bootstrap/f64-word0 1 2)",
    ] {
        let source = format!("(do (def numeric_hash_unpublished 7) {body})");
        let SessionError::Compile(error) = session.eval(&source).unwrap_err() else {
            panic!("{source}");
        };
        assert!(error.span.start < error.span.end && error.span.end <= source.len());
        assert!(session.eval("numeric_hash_unpublished").is_err());
    }
    for source in [
        "(hash-double)", "(hash-double 1 2)", "(hash-combine 1)", "(hash-combine 1 2 3)",
        "(hash-double (fn [] 1))",
        "(suss.bootstrap/f64-word0 nil)",
        "(suss.bootstrap/f64-word4 \"1\")",
        "(let [f hash-double] (f))",
        "(let [f hash-combine] (f 1))",
    ] {
        session.collect().unwrap();
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        assert_eq!(
            numeric_hash_number(&mut session, "(hash-double 1.5)"),
            63551.0
        );
    }
}

#[test]
fn numeric_hash_aliases_and_private_adapters_validate_in_both_phases() {
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session
        .eval("(ns numeric.alias (:require [cljs.core :as c]))")
        .unwrap();
    assert_eq!(
        numeric_hash_number(&mut session, "(c/hash-double 1.5)"),
        63551.0
    );
    assert_eq!(
        numeric_hash_number(
            &mut session,
            "(let [hash-double (fn [x] 7)] (hash-double 1.5))"
        ),
        7.0
    );
    for phase in [Phase::Runtime, Phase::Macro] {
        for source in [
            "(suss.bootstrap/f64-coerce nil)",
            "(suss.bootstrap/f64-word0 1.5)",
            "(suss.bootstrap/f64-word4 -0.0)",
        ] {
            let fragment = prepare_fragment(source, &Environment::default(), phase).unwrap();
            suss_compile::runtime_abi::verify_artifact(
                &fragment.wasm,
                &suss_compile::runtime_abi::Manifest::default(),
            )
            .unwrap();
        }
    }
}
