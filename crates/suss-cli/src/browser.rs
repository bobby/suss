//! Browser packaging consumes the same checked component as the native runner.
//! Never re-evaluate macros or synthesize a second source binding table here.
use js_component_bindgen::{InstantiationMode, TranspileOpts};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path};
use suss_compile::{build_cache, portable::artifact_identity, runtime_abi};

type Files = BTreeMap<String, Vec<u8>>;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn package(component: &[u8]) -> Result<Files, String> {
    let bindings = js_component_bindgen::transpile(
        component,
        TranspileOpts {
            name: "bindings".into(),
            instantiation_mode: Some(InstantiationMode::Async),
            supports_wasm_exnref: true,
            nodejs_compat_disabled: true,
            base64_cutoff: 0,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Unable to generate browser bindings: {e:#}"))?;
    let mut files = Files::new();
    for (name, data) in bindings.files {
        if !Path::new(&name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            || files.insert(name.clone(), data).is_some()
        {
            return Err(format!("Invalid generated browser asset {name:?}"));
        }
    }

    let abi = runtime_abi::Manifest::default();
    let modules: BTreeMap<_, _> = files
        .iter()
        .filter(|(name, _)| name.ends_with(".wasm"))
        .map(|(name, data)| (name, digest(data)))
        .collect();
    let manifest = json!({
        "format": 1,
        "compiler": abi.compiler,
        "compilerSource": artifact_identity::compiler_source_sha256(),
        "runtimeAbi": abi.runtime_abi,
        "wasmTools": abi.wasm_tools,
        "component": digest(component),
        "modules": modules,
        "bindings": digest(&files["bindings.js"]),
    });
    let id = digest(manifest.to_string().as_bytes());
    let loader = include_str!("browser/index.js")
        .replace("__SUSS_MANIFEST__", &manifest.to_string())
        .replace("__SUSS_ID__", &id);
    files
        .get_mut("bindings.js")
        .unwrap()
        .extend_from_slice(format!("\nexport const sussPackageId = '{id}';\n").as_bytes());
    files.insert("index.js".into(), loader.into_bytes());
    files.insert(
        "index.d.ts".into(),
        include_bytes!("browser/index.d.ts").to_vec(),
    );
    files.insert(
        "suss-package.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    );
    files.insert(
        "package.json".into(),
        br#"{
  "type": "module",
  "private": true,
  "main": "./index.js",
  "types": "./index.d.ts",
  "exports": {".": {"types": "./index.d.ts", "default": "./index.js"}}
}
"#
        .to_vec(),
    );
    for (name, data) in [
        (
            "LICENSE-MIT",
            include_bytes!("../../../LICENSE-MIT").as_slice(),
        ),
        (
            "LICENSE-APACHE",
            include_bytes!("../../../LICENSE-APACHE").as_slice(),
        ),
        (
            "LICENSE-EPL",
            include_bytes!("../../../runtime/core-import/LICENSE").as_slice(),
        ),
        (
            "licenses/NOTICE",
            include_bytes!("../../../runtime/numeric/NOTICE").as_slice(),
        ),
        (
            "licenses/Rust-1.98.0-COPYRIGHT-library.html",
            include_bytes!("../../../runtime/numeric/licenses/Rust-1.98.0-COPYRIGHT-library.html")
                .as_slice(),
        ),
        (
            "licenses/ryu-js-APACHE.txt",
            include_bytes!("../../../runtime/numeric/licenses/ryu-js-APACHE.txt").as_slice(),
        ),
        (
            "licenses/ryu-js-BOOST.txt",
            include_bytes!("../../../runtime/numeric/licenses/ryu-js-BOOST.txt").as_slice(),
        ),
        (
            "licenses/epl-v10.html",
            include_bytes!("../../../runtime/core-import/epl-v10.html").as_slice(),
        ),
        ("NOTICE", include_bytes!("browser/NOTICE").as_slice()),
    ] {
        files.insert(name.into(), data.to_vec());
    }
    Ok(files)
}

fn write_package(directory: &Path, files: Files) -> Result<(), String> {
    use std::fs;
    fs::create_dir_all(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    let updating = directory.join("suss-package.json").is_file();
    for name in files.keys() {
        let mut path = directory.to_owned();
        for part in Path::new(name).iter() {
            path.push(part);
            if path.is_symlink() {
                return Err(format!("Refusing to replace symlink {}", path.display()));
            }
        }
        if !updating && path.exists() {
            return Err(format!(
                "Browser asset {} already exists in an unrelated directory",
                path.display()
            ));
        }
    }
    // Publish the entry point last. A mixed deployment fails its manifest check.
    for (name, bytes) in files
        .iter()
        .filter(|(n, _)| *n != "index.js")
        .chain(files.get_key_value("index.js"))
    {
        let path = directory.join(name);
        fs::create_dir_all(path.parent().unwrap())
            .and_then(|()| build_cache::write_output(&path, bytes))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

pub(super) fn publish(directory: &Path, component: &[u8]) {
    if let Err(e) = package(component).and_then(|files| write_package(directory, files)) {
        eprintln!("Browser packaging failed: {e}");
        std::process::exit(1);
    }
    println!(
        "Generated browser module {}",
        directory.join("index.js").display()
    );
}
