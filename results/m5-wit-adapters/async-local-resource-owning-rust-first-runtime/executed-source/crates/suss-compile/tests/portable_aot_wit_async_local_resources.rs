//! Public file-AOT regression for asynchronous Source-defined resources.
//! Original Suss fixture, MIT OR Apache-2.0. Runtime acceptance is a separate gate.
#![cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};
use suss_compile::portable_aot::{AotOptions, AsyncImportMapping, compile_file_with_options};
use suss_reader::Symbol;

const CANONICAL: &str = "test:async-local-probe/counters@1.0.0";
const SOURCE: &str = r#"(ns app (:require [host] [suss.async]) (:require-macros [suss.async :refer [future await]]))
(def gates (atom {}))
(defn destroy [state] (host/dropped (:value state)))
(defn make [value] (suss.resource/create "RESOURCE_CONTEXT#counter" {:value value} destroy))
(defn read [owner] (:value (suss.resource/state owner)))
(defn pause [ticket] PAUSE_BODY)
(defn inspect [owner ticket]
 (future (let [before (suss.resource/state owner)]
  (await (pause ticket))
  (when-not (identical? before (suss.resource/state owner)) (throw "local backing state changed"))
  (:value before))))
(defn relay [owner ticket]
 (future (let [before (suss.resource/state owner)]
  (await (pause ticket))
  (when-not (identical? before (suss.resource/state owner)) (throw "local owning state changed"))
  owner)))"#;

#[derive(Clone, Copy, Debug)]
enum Profile {
    Method,
    Static,
    Borrow,
    Own,
}
impl Profile {
    fn label(self) -> &'static str {
        match self {
            Self::Method => "method",
            Self::Static => "static",
            Self::Borrow => "borrow",
            Self::Own => "own",
        }
    }
    fn member(self) -> (&'static str, &'static str) {
        match self {
            Self::Method => ("[method]counter.inspect", "inspect"),
            Self::Static => ("[static]counter.inspect", "inspect"),
            Self::Borrow => ("inspect", "inspect"),
            Self::Own => ("relay", "relay"),
        }
    }
}
fn wit(profile: Profile, canonical: bool, pending: bool) -> String {
    let member = match profile {
        Profile::Method => "inspect:async func(ticket:u32)->u64;",
        Profile::Static => "inspect:static async func(owner:borrow<counter>,ticket:u32)->u64;",
        Profile::Borrow | Profile::Own => "",
    };
    let function = match profile {
        Profile::Borrow => "inspect:async func(owner:borrow<counter>,ticket:u32)->u64;",
        Profile::Own => "relay:async func(owner:own<counter>,ticket:u32)->own<counter>;",
        _ => "",
    };
    let exported = if canonical {
        "counters"
    } else {
        "api:counters"
    };
    let wait = if pending {
        "import wait:async func(ticket:u32)->bool;"
    } else {
        ""
    };
    format!(
        "package test:async-local-probe@1.0.0;\ninterface counters {{resource counter {{constructor(value:u64);read:func()->u64;{member}}} {function}}}\nworld api {{import dropped:func(value:u64);{wait}export {exported};}}"
    )
}
fn options(profile: Profile, path: &str, pending: bool) -> AotOptions {
    let (member, function) = profile.member();
    AotOptions {
        imports: vec![("dropped".into(), Symbol::namespaced("host", "dropped"))],
        async_imports: if pending {
            vec![AsyncImportMapping {
                wit_name: "wait".into(),
                source: Symbol::namespaced("host", "wait"),
            }]
        } else {
            vec![]
        },
        exports: [
            ("[constructor]counter", "make"),
            ("[method]counter.read", "read"),
            (member, function),
        ]
        .into_iter()
        .map(|(member, source)| {
            (
                format!("{path}#{member}"),
                Symbol::namespaced("app", source),
            )
        })
        .collect(),
        ..Default::default()
    }
}

#[test]
fn public_aot_accepts_async_local_methods_statics_and_freestanding_transfers() {
    let mut failures = Vec::new();
    for profile in [
        Profile::Method,
        Profile::Static,
        Profile::Borrow,
        Profile::Own,
    ] {
        for canonical in [false, true] {
            for pending in [false, true] {
                let path = if canonical { CANONICAL } else { "api" };
                let schema = wit(profile, canonical, pending);
                let source = SOURCE.replace("RESOURCE_CONTEXT", path).replace(
                    "PAUSE_BODY",
                    if pending {
                        "(host/wait ticket)"
                    } else {
                        "(let [gate (suss.async/completion)] (swap! gates assoc ticket gate) gate)"
                    },
                );
                let options = options(profile, path, pending);
                let mut resolve = wit_parser::Resolve::default();
                let package = resolve.push_str("api.wit", &schema).unwrap();
                let world = resolve.select_world(&[package], Some("api")).unwrap();
                let selected = &resolve.worlds[world];
                let mut imports = Vec::new();
                for (key, item) in &selected.imports {
                    let wit_parser::WorldItem::Function(function) = item else {
                        panic!("local fixture acquired a hidden provider or world type import")
                    };
                    let name = resolve.name_world_key(key);
                    assert_eq!(function.kind.is_async(), name == "wait");
                    imports.push(name);
                }
                imports.sort();
                let mut mapped = options
                    .imports
                    .iter()
                    .map(|m| m.0.clone())
                    .chain(options.async_imports.iter().map(|m| m.wit_name.clone()))
                    .collect::<Vec<_>>();
                mapped.sort();
                assert_eq!(imports, mapped);
                assert_eq!(selected.exports.len(), 1);
                let (key, item) = selected.exports.iter().next().unwrap();
                assert_eq!(resolve.name_world_key(key), path);
                let wit_parser::WorldItem::Interface { id, .. } = item else {
                    panic!("missing defining local interface")
                };
                let interface = &resolve.interfaces[*id];
                let resource = interface.types["counter"];
                assert!(matches!(
                    resolve.types[resource].kind,
                    wit_parser::TypeDefKind::Resource
                ));
                assert_eq!(
                    resolve.types[resource].owner,
                    wit_parser::TypeOwner::Interface(*id)
                );
                let mut exports = Vec::new();
                let mut asynchronous = 0;
                for (name, function) in &interface.functions {
                    exports.push(format!("{path}#{name}"));
                    if !function.kind.is_async() {
                        continue;
                    }
                    asynchronous += 1;
                    match (&profile, &function.kind) {
                        (Profile::Method, wit_parser::FunctionKind::AsyncMethod(owner)) => {
                            assert_eq!(*owner, resource);
                            assert_eq!(function.params[0].name, "self");
                        }
                        (Profile::Static, wit_parser::FunctionKind::AsyncStatic(owner)) => {
                            assert_eq!(*owner, resource)
                        }
                        (
                            Profile::Borrow | Profile::Own,
                            wit_parser::FunctionKind::AsyncFreestanding,
                        ) => (),
                        _ => panic!("unexpected upstream async kind"),
                    }
                    assert_eq!(function.params.len(), 2);
                    let wit_parser::Type::Id(handle) = function.params[0].ty else {
                        panic!("missing handle parameter")
                    };
                    match (&profile, &resolve.types[handle].kind) {
                        (
                            Profile::Own,
                            wit_parser::TypeDefKind::Handle(wit_parser::Handle::Own(owner)),
                        ) => assert_eq!(*owner, resource),
                        (_, wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(owner))) => {
                            assert_eq!(*owner, resource)
                        }
                        _ => panic!("wrong owning/borrowed resource context"),
                    }
                }
                assert_eq!(asynchronous, 1);
                exports.sort();
                let mut mapped = options
                    .exports
                    .iter()
                    .map(|m| m.0.clone())
                    .collect::<Vec<_>>();
                mapped.sort();
                assert_eq!(exports, mapped);
                let directory = tempfile::tempdir().unwrap();
                let source_path = directory.path().join("app.sus");
                let wit_path = directory.path().join("api.wit");
                std::fs::write(&source_path, &source).unwrap();
                std::fs::write(&wit_path, &schema).unwrap();
                let label = format!(
                    "local-probe-{}-canonical-{canonical}-pending-{pending}",
                    profile.label()
                );
                println!(
                    "public-file-aot {label} complete-imports={imports:?} complete-exports={exports:?} local-defining-interface=true implicit-or-explicit-handle-checked=true compiler-source-sha256={} source-sha256={:x} wit-sha256={:x}",
                    suss_compile::compiler_source_sha256(),
                    Sha256::digest(&source),
                    Sha256::digest(&schema)
                );
                match compile_file_with_options(&source_path, &wit_path, Some("api"), &[], &options)
                {
                    Ok(bytes) => {
                        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                            .validate_all(&bytes)
                            .unwrap();
                        if let Some(path) = std::env::var_os("SUSS_ASYNC_LOCAL_ARTIFACT_DIR") {
                            std::fs::create_dir_all(&path).unwrap();
                            std::fs::write(
                                std::path::Path::new(&path).join(format!("{label}.wasm")),
                                &bytes,
                            )
                            .unwrap();
                        }
                        println!(
                            "artifact={label} bytes={} sha256={:x} validation-only=true runtime-unexecuted=true",
                            bytes.len(),
                            Sha256::digest(&bytes)
                        );
                    }
                    Err(error) => {
                        println!(
                            "public-aot-rejected label={label} before-artifact=true runtime-unexecuted=true error={error}"
                        );
                        failures.push(label);
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "public AOT refused local asynchronous resource profiles: {failures:?}"
    );
}

#[path = "support/async_local_resource_lifetimes.rs"]
mod lifetimes;

#[path = "support/async_local_resource_authority.rs"]
mod authority;
