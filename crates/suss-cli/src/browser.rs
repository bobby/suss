//! Browser packaging consumes the same checked component as the native runner.
//! Never re-evaluate macros or synthesize a second source binding table here.
pub(super) mod contract;
mod plan;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use suss_compile::{build_cache, portable::artifact_identity, runtime_abi};

pub(super) type Files = BTreeMap<String, Vec<u8>>;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn package(component: &[u8]) -> Result<Files, String> {
    let mut files = Files::new();
    let contract = contract::decode(component, &mut files)?;
    if contract["imports"]
        .as_object()
        .unwrap()
        .keys()
        .any(|key| key.starts_with("suss:browser/") || key.starts_with("wasi:clocks/"))
    {
        files.insert(
            "host.js".into(),
            include_bytes!("../../../runtime/browser/host.js").to_vec(),
        );
        files.insert(
            "host.d.ts".into(),
            include_bytes!("../../../runtime/browser/host.d.ts").to_vec(),
        );
    }
    let (links, optimization) = plan::extract(component, &mut files)?;
    let js = [
        include_str!("browser/values.js"),
        include_str!("browser/tasks.js"),
        include_str!("browser/link.js"),
    ]
    .join("\n")
    .replace("__SUSS_LINKS__", &links.to_string())
    .replace("__SUSS_WORLD__", &contract.to_string());
    let binding_digest = digest(js.as_bytes());
    let cache = include_str!("browser/cache.js");
    let cache_digest = digest(cache.as_bytes());
    files.insert(
        format!("cache-{cache_digest}.js"),
        cache.replace("__SUSS_CACHE_ID__", &cache_digest).into_bytes(),
    );
    let abi = runtime_abi::Manifest::default();
    let modules: BTreeMap<_, _> = files
        .iter()
        .filter(|(name, _)| name.ends_with(".wasm"))
        .map(|(name, data)| (name, digest(data)))
        .collect();
    let host: BTreeMap<_, _> = files
        .iter()
        .filter(|(key, _)| key.starts_with("host."))
        .map(|(key, bytes)| (key, digest(bytes)))
        .collect();
    let mut manifest = json!({
        "host": host,
        "format": 2,
        "cache": cache_digest,
        "compiler": abi.compiler,
        "compilerSource": artifact_identity::compiler_source_sha256(),
        "runtimeAbi": abi.runtime_abi,
        "wasmTools": abi.wasm_tools,
        "component": digest(component),
        "modules": modules,
        "bindings": binding_digest,
        "imports": contract["imports"].as_object().unwrap().keys().collect::<Vec<_>>(),
    });
    if let Some(settings) = optimization {
        manifest["optimization"] = json!(settings);
    }
    let id = digest(manifest.to_string().as_bytes());
    let loader = include_str!("browser/index.js")
        .replace("__SUSS_MANIFEST__", &manifest.to_string())
        .replace("__SUSS_ID__", &id);
    files.insert(
        format!("bindings-{id}.js"),
        format!("{js}\nexport const sussAssetId = '{id}';\n").into_bytes(),
    );
    files.insert("index.js".into(), loader.into_bytes());
    files.insert(
        "index.d.ts".into(),
        include_bytes!("browser/index.d.ts").to_vec(),
    );
    files.insert(
        "suss-package.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    );
    let mut exports = json!({".": {"types":"./index.d.ts","default":"./index.js"}});
    if files.contains_key("host.js") {
        exports["./host.js"] = json!({"types":"./host.d.ts","default":"./host.js"});
    }
    let metadata = json!({"type":"module","private":true,"main":"./index.js",
        "types":"./index.d.ts","exports":exports});
    files.insert(
        "package.json".into(),
        serde_json::to_vec_pretty(&metadata).unwrap(),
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

pub(super) fn prepare(directory: &Path, component: &[u8]) -> Result<Files, String> {
    let files = package(component)?;
    use std::fs;
    let previous = fs::read(directory.join("suss-package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter(|v| {
            matches!(v["format"].as_u64(), Some(1 | 2))
                && v["modules"].is_object()
                && v["component"].as_str().is_some_and(|s| s.len() == 64)
        });
    let updating = previous.as_ref().is_some_and(|manifest| {
        let id = digest(manifest.to_string().as_bytes());
        fs::read_to_string(directory.join("index.js")).is_ok_and(|loader| loader.contains(&id))
    });
    for name in files.keys() {
        let mut path = directory.to_owned();
        for part in Path::new(name).iter() {
            path.push(part);
            if path.is_symlink() {
                return Err(format!("Refusing to replace symlink {}", path.display()));
            }
        }
        let unowned_host = name.starts_with("host.")
            && !previous.as_ref().is_some_and(|manifest| {
                manifest["host"][name]
                    .as_str()
                    .is_some_and(|hash| fs::read(&path).is_ok_and(|bytes| digest(&bytes) == hash))
            });
        if path.exists() && (!updating || unowned_host || !path.is_file()) {
            return Err(format!(
                "Browser asset {} already exists in an unrelated directory",
                path.display()
            ));
        }
    }
    Ok(files)
}

pub(super) fn write_package(directory: &Path, files: Files) -> Result<(), String> {
    use std::fs;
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
    publish_files(directory, prepare(directory, component));
}

pub(super) fn publish_files(directory: &Path, files: Result<Files, String>) {
    if let Err(e) = files.and_then(|files| write_package(directory, files)) {
        eprintln!("Browser packaging failed: {e}");
        std::process::exit(1);
    }
    println!(
        "Generated browser module {}",
        directory.join("index.js").display()
    );
}
