//! Ordinary Clojure class operations on a builtin context. MIT OR Apache-2.0.
use super::*;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
const SOURCE: &str = r#"(ns app (:require [suss.error-context]))
(def stage (atom "new"))
(defn check []
 (let [a (suss.error-context/new "first") b (suss.error-context/new "second")]
  (try
   (let [klass (do (reset! stage "first-type") (type a)) other (do (reset! stage "second-type") (type b)) same (do (reset! stage "identity") (identical? klass other))]
    (reset! stage "close")
    (suss.error-context/close! a)
    (reset! stage "closed-type")
    [:ok [same (identical? klass (type a))]])
   (catch :default error [:err (str @stage ": " error)])
   (finally (suss.error-context/close! a) (suss.error-context/close! b)))))"#;
const WIT: &str = "package test:context-class;world api {type context=error-context;export check:func()->result<tuple<bool,bool>,string>;}";
#[test]
fn builtin_context_has_a_stable_class_value_before_and_after_close() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&input, SOURCE).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let temporary_output = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary_output.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("error-context-type-value.sus"), SOURCE).unwrap();
    std::fs::write(output.join("error-context-type-value.wit"), WIT).unwrap();
    println!(
        "public-file-aot error-context-type-value compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let bytes = compile_file_with_options(
        &input,
        &wit,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("check".into(), Symbol::namespaced("app", "check"))],
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::write(output.join("error-context-type-value.wasm"), &bytes).unwrap();
    println!(
        "error-context-type-value artifact bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    let engine = super::source_runtime::engine();
    let component = Component::new(engine, &bytes).unwrap();
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    macro_rules! healthy {($value:expr)=>{match $value{Ok(value)=>value,Err(error)=>{drop(store);panic!("context type-value entire failed Store consumed before Native-only error: {error:#}")}}};}
    let instance = healthy!(Linker::<()>::new(engine).instantiate(&mut store, &component));
    let check = healthy!(
        instance
            .get_typed_func::<(), (Result<(bool, bool), String>,)>(&mut store, "check")
    );
    let result = healthy!(check.call(&mut store, ())).0;
    drop(store);
    assert_eq!(
        result,
        Ok((true, true)),
        "ordinary Source class operations must work on a builtin context"
    );
    println!(
        "error-context-type-value type=true stable-across-values=true stable-after-close=true caught-Source-errors=0"
    );
}
