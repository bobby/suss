//! Public file-AOT probe for pending methods that borrow an imported owner.
//! Original Suss fixture, MIT OR Apache-2.0. Execution is a separate gate.
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;
const PROVIDER: &str = "test:async-borrowed-import-probe/storage@1.0.0";
const WIT: &str = r#"package test:async-borrowed-import-probe@1.0.0;
interface storage {
 resource counter {
  constructor(value:u64);
  read:func()->u64;
  read-async:async func(ticket:u32)->u64;
 }
}
world api { import storage; export run:async func(value:u64,ticket:u32)->u64; }
"#;
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defn run [value ticket]
 (future
  (let [owner (host/open value)]
   (try
    (let [answer (await (host/read-async owner ticket))]
     (if (== answer (host/read owner)) answer (throw "borrowed owner/value changed")))
    (finally (suss.resource/close! owner))))))"#;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let temporary = tempfile::tempdir()?;
    let directory = std::env::var_os("SUSS_ASYNC_BORROWED_ARTIFACT_DIR")
        .map_or_else(|| temporary.path().to_owned(), PathBuf::from);
    std::fs::create_dir_all(&directory)?;
    let source = directory.join("app.sus");
    let wit = directory.join("api.wit");
    std::fs::write(&source, SOURCE)?;
    std::fs::write(&wit, WIT)?;
    let options = AotOptions {
        exports: vec![("run".into(), Symbol::namespaced("app", "run"))],
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
        ]
        .into_iter()
        .map(|(path, name)| {
            (
                format!("{PROVIDER}#{path}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: vec![AsyncImportMapping {
            wit_name: format!("{PROVIDER}#[method]counter.read-async"),
            source: Symbol::namespaced("host", "read-async"),
        }],
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit)?;
    let world = resolve.select_world(&[package], Some("api"))?;
    let mut actual = Vec::new();
    let mut methods = 0;
    for (key, item) in &resolve.worlds[world].imports {
        let wit_parser::WorldItem::Interface { id, .. } = item else {
            panic!("unexpected probe import")
        };
        for (name, function) in &resolve.interfaces[*id].functions {
            actual.push(format!("{}#{name}", resolve.name_world_key(key)));
            if let wit_parser::FunctionKind::AsyncMethod(resource) = function.kind {
                assert_eq!(name, "[method]counter.read-async");
                assert_eq!(function.params.len(), 2);
                assert_eq!(function.params[0].name, "self");
                let wit_parser::Type::Id(receiver) = function.params[0].ty else {
                    panic!("implicit method receiver is not a handle")
                };
                assert!(
                    matches!(resolve.types[receiver].kind, wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(id)) if id == resource)
                );
                methods += 1;
            }
        }
    }
    let mut mapped = options
        .imports
        .iter()
        .map(|m| m.0.clone())
        .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
        .collect::<Vec<_>>();
    mapped.sort();
    actual.sort();
    assert_eq!(actual, mapped);
    assert_eq!(methods, 1);
    println!(
        "public-file-aot async-borrowed-import compiler-source-sha256={} upstream-AsyncMethod=1 implicit-borrowed-self=true complete-paths={actual:?} source-sha256={:x} wit-sha256={:x}",
        suss_compile::compiler_source_sha256(),
        Sha256::digest(SOURCE),
        Sha256::digest(WIT)
    );
    let bytes = match compile_file_with_options(&source, &wit, Some("api"), &[], &options) {
        Ok(bytes) => bytes,
        Err(error) => {
            println!("public-aot-rejected-before-artifact={error}");
            return Err(error.into());
        }
    };
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)?;
    std::fs::write(directory.join("probe.wasm"), &bytes)?;
    println!(
        "public-aot-validated bytes={} sha256={:x} runtime-unexecuted=true",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    Ok(())
}
