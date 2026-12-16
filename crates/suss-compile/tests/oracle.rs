//! JVM expression results and independent decoding of Suss throw payloads.
#[path = "../../suss-cli/tests/support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_test_support::portable_decode;

use portable_decode::{Decoder, Observation};

use std::sync::OnceLock;
use suss_compile::{
    Compiler,
    portable_session::{Session, SessionError, SessionOptions},
};
use wasmtime::{Config, Engine};

fn engine() -> Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut cfg = Config::new();
            cfg.wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .consume_fuel(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&cfg).unwrap()
        })
        .clone()
}

fn keyword(name: &str) -> Observation {
    Observation::Keyword(None, name.encode_utf16().collect())
}

fn thrown(payload: Observation, effects: Vec<Observation>) -> Observation {
    Observation::Vector(vec![
        Observation::Vector(vec![Observation::Bool(true), payload]),
        Observation::Vector(effects),
    ])
}

type Failure = (String, String);
fn failure(stage: &str, error: impl std::fmt::Display) -> Failure {
    (stage.into(), error.to_string())
}

fn observe(compiler: &mut Compiler, engine: &Engine, expr: &str) -> Result<Observation, Failure> {
    let source = format!(
        "(let [trace (atom [])] (let [outcome (try [false {}] (catch :default error [true error]))] [outcome (deref trace)]))",
        expr
    );
    let artifact = compiler
        .compile_expr_cached(&source)
        .map_err(|error| failure("compile", error))?;
    let mut session = Session::with_engine(
        engine.clone(),
        SessionOptions {
            fuel_per_operation: 20_000_000,
            ..Default::default()
        },
    )
    .map_err(|error| failure("host", error))?;
    let (result, mut decoder) = artifact
        .execute_with_core(&mut session, |session| Decoder::capture(session, 100_000))
        .map_err(|error| match error {
            SessionError::Trap(error) => failure("trap", format!("{error:#}")),
            SessionError::Language(_) => failure(
                "execution",
                "uncaught language exception outside observation wrapper",
            ),
            SessionError::Compile(error) => failure("compile", error),
            SessionError::Module(error) => failure("dependency", error),
            error => failure("host", error),
        })?;
    let result = result.ok_or_else(|| failure("artifact", "missing expression result"))?;
    session.collect().map_err(|error| failure("gc", error))?;
    decoder
        .decode_session(&mut session, &result)
        .map_err(|error| failure("decode", error))
}

#[test]
fn expression_effects_match_jvm_clojure() {
    let mut session = Session::new_repl().unwrap();
    jvm_oracle::assert_matches_jvm(
        include_str!("../../../tests/oracle/expression-effects-cases.json"),
        None,
        &mut session,
    );
}

#[test]
fn a_thrown_value_survives_finally_with_effects_in_order() {
    let result = observe(&mut Compiler::new(), &engine(),
        "(try (do (swap! trace conj :body) (throw \"probe\")) (finally (swap! trace conj :cleanup)))",
    ).unwrap();
    assert_eq!(
        result,
        thrown(
            Observation::String("probe".encode_utf16().collect()),
            vec![keyword("body"), keyword("cleanup")]
        )
    );
}

#[test]
fn caught_values_and_partial_effects_are_independently_decoded() {
    let engine = engine();
    let mut compiler = Compiler::new();
    for (source, expected) in [
        ("nil", Observation::Nil),
        ("false", Observation::Bool(false)),
        ("0", Observation::Long(0)),
        ("0.0", Observation::Number(0)),
        (
            "\"probe\"",
            Observation::String("probe".encode_utf16().collect()),
        ),
        (
            "{:reason :expected}",
            Observation::Map(vec![(keyword("reason"), keyword("expected"))]),
        ),
    ] {
        let expr = format!("(do (swap! trace conj :before) (throw {source}))");
        let result = observe(&mut compiler, &engine, &expr).unwrap();
        assert_eq!(result, thrown(expected, vec![keyword("before")]));
    }
}

#[test]
fn fuel_trap_is_not_a_caught_language_exception() {
    let failure = observe(
        &mut Compiler::new(),
        &engine(),
        "(loop [i 0] (recur (inc i)))",
    )
    .unwrap_err();
    assert_eq!(failure.0, "trap", "{failure:?}");
    assert!(failure.1.contains("fuel"), "{}", failure.1);
}
