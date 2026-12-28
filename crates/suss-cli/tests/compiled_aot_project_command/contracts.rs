use super::{Command, success};

#[test]
fn project_basis_contracts_only_checks_world_without_loading_provider() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/components {demo/native {:local/root "provider.wasm"}}
       :suss/builds {:app {:wit "api.wit" :providers {"answer" {:component demo/native}}}}}"#,
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.join("nested"))
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let inspect = || {
        let result = cli(&["basis", "--contracts-only", "--format", "json"]);
        success(&result);
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let contracts = inspect();
    let report = &contracts["contracts"];
    assert_eq!(report["builds"][":app"]["world"], "app");
    assert_eq!(
        report["builds"][":app"]["providers"]["answer"]["component"],
        "demo/native"
    );
    assert!(report["components"].as_object().unwrap().is_empty());
    assert!(!cli(&["basis"]).status.success());
    fs::write(root.join("provider.wasm"), b"\0asm\x01\0\0\0").unwrap();
    assert_eq!(contracts, inspect());
    let check = cli(&["deps", "check"]);
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("bare core"));
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u64; }",
    )
    .unwrap();
    assert_ne!(
        report["packages"][":app/wit"]["sha256"],
        inspect()["contracts"]["packages"][":app/wit"]["sha256"]
    );
}

#[test]
fn compose_transitive_providers_then_remove_sources_and_invoke() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let consumer = |import: &str, export: &str| {
        wat::parse_str(format!(
            r#"(component
      (import "{import}" (func $imp (result u32)))
      (core func $lower (canon lower (func $imp)))
      (core module $m
        (import "i" "f" (func $f (result i32)))
        (func (export "out") (result i32) call $f i32.const 1 i32.add))
      (core instance $i (instantiate $m (with "i" (instance (export "f" (func $lower))))))
      (func (export "{export}") (result u32) (canon lift (core func $i "out"))))"#
        ))
        .unwrap()
    };
    let provider = |n: u32| {
        wat::parse_str(format!(
            r#"(component
      (core module $m (func (export "f") (result i32) i32.const {n}))
      (core instance $i (instantiate $m))
      (func (export "value") (result u32) (canon lift (core func $i "f"))))"#
        ))
        .unwrap()
    };
    fs::write(
        root.join("app.wit"),
        "package demo:app; world app { import next: func() -> u32; export run: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/components
        {demo/middle {:local/root "middle.wasm" :providers {"value" {:component demo/leaf}}}
         demo/leaf {:local/root "leaf.wasm"}}
       :suss/builds {:app {:wit "app.wit" :namespace app :bindings host
                            :output "suss.wasm" :exports {"run" app/run}
                            :providers {"next" {:component demo/middle}}}}}"#,
    )
    .unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/app.cljc"),
        "(ns app (:require [host :as h])) (defn run [] (+ 1 (h/next)))",
    )
    .unwrap();
    fs::write(root.join("app.wasm"), consumer("next", "run")).unwrap();
    fs::write(root.join("middle.wasm"), consumer("value", "next")).unwrap();
    let cli = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&result);
        String::from_utf8(result.stdout).unwrap()
    };
    for value in [39, 40] {
        fs::write(root.join("leaf.wasm"), provider(value)).unwrap();
        if value == 39 {
            let manifest = fs::read_to_string(root.join("deps.edn")).unwrap();
            let rejected = |args: &[&str]| {
                let out = Command::new(env!("CARGO_BIN_EXE_suss"))
                    .current_dir(root)
                    .arg("-Srepro")
                    .args(args)
                    .output()
                    .unwrap();
                assert!(!out.status.success());
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("aliases a composition input"),
                    "{out:?}"
                );
            };
            for path in ["leaf.wasm", "deps.edn", "app.wit"] {
                let original = fs::read(root.join(path)).unwrap();
                rejected(&["compose", "app.wasm", "--build", "app", "-o", path]);
                assert_eq!(fs::read(root.join(path)).unwrap(), original);
            }
            fs::write(
                root.join("deps.edn"),
                manifest.replace("suss.wasm", "leaf.wasm"),
            )
            .unwrap();
            for command in ["check", "compile"] {
                rejected(&[command, "--build", "app"]);
                assert_eq!(fs::read(root.join("leaf.wasm")).unwrap(), provider(value));
            }
            fs::write(root.join("deps.edn"), manifest).unwrap();
            cli(&["check", "--build", "app"]);
            assert!(!root.join("suss.wasm").exists());
        }
        // Without a selection, every named build is compiled and linked.
        if value == 39 {
            cli(&["compile", "--build", "app"]);
        } else {
            cli(&["compile"]);
        }
        assert_eq!(
            cli(&["run", "suss.wasm", "--invoke", "run"]).trim(),
            (value + 2).to_string()
        );
        assert_eq!(
            cli(&["run", "--build", "app", "app.wasm", "--invoke", "run"]).trim(),
            (value + 2).to_string()
        );
        let check = cli(&["compose", "--build", "app", "app.wasm", "--plan"]);
        let plan: serde_json::Value = serde_json::from_str(&check).unwrap();
        assert_eq!(plan["host-imports"], serde_json::json!([]));
        assert_eq!(
            plan["requirements"],
            serde_json::json!({"imports":["next"],"exports":["run"]})
        );
        fs::write(root.join("report.json"), plan["requirements"].to_string()).unwrap();
        assert_eq!(
            cli(&[
                "compose",
                "--build",
                "app",
                "app.wasm",
                "--requirements",
                "report.json",
                "--plan"
            ]),
            check
        );
        assert_eq!(plan["exports"], serde_json::json!(["run"]));
        assert_eq!(plan["edges"].as_array().unwrap().len(), 2);
        let output = format!("out-{value}.wasm");
        assert_eq!(
            cli(&["compose", "--build", "app", "app.wasm", "-o", &output]),
            check
        );
    }
    for path in [
        "app.wit",
        "deps.edn",
        "app.wasm",
        "middle.wasm",
        "leaf.wasm",
    ] {
        fs::remove_file(root.join(path)).unwrap();
    }
    for (output, expected) in [
        ("out-39.wasm", "41"),
        ("out-40.wasm", "42"),
        ("suss.wasm", "42"),
    ] {
        assert_eq!(cli(&["run", output, "--invoke", "run"]).trim(), expected);
    }
}

#[test]
fn migrate_and_select_named_native_and_browser_targets() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("app")).unwrap();
    fs::write(root.join("app/demo.cljc"), "(ns demo) (defn answer [] 42)").unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:example; world api { export answer: func() -> u32; }",
    )
    .unwrap();
    let original = r#"{:src-paths ["app"] :worlds {:api {:namespace demo :wit "api.wit"
        :exports {"answer" demo/answer} :output "old.wasm"}}}"#;
    fs::write(root.join("deps.sus"), original).unwrap();
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap()
    };
    cli(&["compile"]);
    let first = cli(&["run", "old.wasm", "--invoke", "answer"]);
    assert_eq!(first.trim(), "42");
    let preview = cli(&["config", "migrate", "--dry-run"]);
    assert!(!root.join("deps.edn").exists());
    cli(&["config", "migrate"]);
    assert_eq!(fs::read_to_string(root.join("deps.sus")).unwrap(), original);
    assert_eq!(fs::read_to_string(root.join("deps.edn")).unwrap(), preview);
    let named = format!(
        r#"{} :suss/builds {{:native {{:world :api :target :wasi :output "new.wasm"}}
        }}
        :aliases {{:dev {{:suss/build :web}}}}}}"#,
        preview.trim().strip_suffix('}').unwrap()
    );
    fs::write(root.join("deps.edn"), &named).unwrap();
    let foreign = r#"{:source-paths ["app"] :builds {:web {:modules {:main {:entries [demo]}} :target :browser :output-dir "dist"}}}"#;
    fs::write(root.join("shadow-cljs.edn"), foreign).unwrap();
    let import = [
        "config",
        "import",
        "shadow-cljs.edn",
        "--dry-run",
        "--world",
        "api",
    ];
    let imported = cli(&import);
    assert_eq!(fs::read_to_string(root.join("deps.edn")).unwrap(), named);
    fs::write(root.join("deps.edn"), &imported).unwrap();
    assert_eq!(cli(&import), imported);
    assert_eq!(
        fs::read_to_string(root.join("shadow-cljs.edn")).unwrap(),
        foreign
    );
    cli(&["check", "--build", "native"]);
    assert!(!root.join("new.wasm").exists());
    cli(&["-A:dev", "compile", "--build", "native"]);
    assert_eq!(cli(&["run", "new.wasm", "--invoke", "answer"]), first);
    cli(&["check", "--build", "web"]);
    assert!(!root.join("dist").exists());
    cli(&["-A:dev", "compile"]);
    assert!(root.join("dist/index.js").is_file());
}

#[cfg(unix)]
#[test]
fn live_provider_initializers_repeated_calls_and_reset_use_one_session_instance() {
    use std::{fs,io::Write,process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("api.wit"),"package demo:counter; world app { import step: func(x: u32) -> u32; }").unwrap();
    fs::write(root.join("deps.edn"),r#"{:suss/components {demo/provider {:local/root "counter.wasm"}}
      :suss/builds {:app {:wit "api.wit" :bindings demo.host :providers {"step" {:component demo/provider}}}}}"#).unwrap();
    fs::write(root.join("src/counter_test.cljc"),r#"(ns counter-test
        (:require [demo.host :as h] [clojure.test :refer [deftest is]]))
      (def first-result (h/step 41))
      (deftest state (is (= 42 first-result)) (is (= 43 (h/step 41))))"#).unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_suss"));
        cmd.current_dir(root).args(["-Srepro", "--offline"]);
        cmd
    };
    let test = || cli().args(["test","--build","app","--compile-fuel","1000000000"]).output().unwrap();
    let missing = test();
    assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains("demo/provider"));
    fs::write(root.join("counter.wasm"),wat::parse_str(r#"(component
      (core module $m
        (global $count (mut i32) (i32.const 0))
        (func (export "step") (param i32) (result i32)
          global.get $count i32.const 1 i32.add global.set $count
          global.get $count local.get 0 i32.add))
      (core instance $i (instantiate $m))
      (func (export "step") (param "x" u32) (result u32)
        (canon lift (core func $i "step"))))"#).unwrap()).unwrap();
    let result = test();
    success(&result);
    assert!(String::from_utf8_lossy(&result.stdout).contains("2 assertions"));
    let mut child = cli().args(["repl","--build","app"]).stdin(Stdio::piped())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"(require 'demo.host)\n(demo.host/step 41)\n(demo.host/step 41)\n:reset\n(require 'demo.host)\n(demo.host/step 41)\n").unwrap();
    let result = child.wait_with_output().unwrap();
    success(&result);
    assert!(result.stderr.is_empty(),"{result:?}");
    let values: Vec<_> = String::from_utf8_lossy(&result.stdout).lines().filter_map(|line|line.parse::<i64>().ok()).collect();
    assert_eq!(values,[42,43,42]);
}

#[test]
fn dependency_update_resolves_artifacts_before_world_bindings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("suss.lock.edn"), "{corrupt").unwrap();
    std::fs::write(root.join("deps.edn"), r#"
        {:suss/worlds {:app {:wit "unbuilt.wit" :bindings demo.host}}}"#).unwrap();
    for args in [&["deps","update"][..], &["deps","verify"], &["--locked","-P"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro","--offline"])
            .args(args)
            .output().unwrap();
        success(&output);
    }
}

#[cfg(unix)]
#[test]
fn moved_registry_tag_stays_pinned_until_update_and_then_rebuilds() {
    use sha2::{Digest, Sha256};
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["bin", "registry", "src"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    // Serve recorded references. Failures print a credential on both streams.
    let oras = root.join("bin/oras");
    fs::write(
        &oras,
        format!(
            r#"#!/bin/sh
for arg; do ref=$arg; done
file="{}/$(printf %s "$ref" | tr '/:@' '___')"
if [ -f "$file" ]; then exec cat "$file"; fi
echo SECRET; echo SECRET >&2; exit 1
"#,
            root.join("registry").display()
        ),
    )
    .unwrap();
    fs::set_permissions(&oras, fs::Permissions::from_mode(0o755)).unwrap();
    let hash = |data: &[u8]| format!("sha256:{:x}", Sha256::digest(data));
    let store = |reference: String, data: &[u8]| {
        let name = reference.replace(['/', ':', '@'], "_");
        fs::write(root.join("registry").join(name), data).unwrap();
    };
    let repo = "reg.example/demo/api";
    let publish = |tag: &str, wit: &str, served: &str| {
        let blob = hash(wit.as_bytes());
        let manifest = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 2,
            "layers": [{"mediaType": "application/wit", "digest": blob, "size": wit.len()}]
        }))
        .unwrap();
        store(format!("{repo}:{tag}"), &manifest);
        store(format!("{repo}@{}", hash(&manifest)), &manifest);
        store(format!("{repo}@{blob}"), served.as_bytes());
    };
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .env("PATH", &path)
            .env("SUSS_GIT_DIR", root.join("cache"))
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let failure = |args: &[&str], expected: &str| {
        let output = cli(args);
        let text = format!("{output:?}");
        assert!(!output.status.success() && text.contains(expected), "{text}");
        assert!(!text.contains("SECRET"), "{text}");
    };
    let project = |tag: &str| {
        fs::write(
            root.join("deps.edn"),
            format!(
                r#"{{:suss/wit {{demo/api {{:oci/repo "{repo}" :oci/version "{tag}"}}}}
                    :suss/worlds {{:app {{:namespace app :wit demo/api :exports {{"answer" app/answer}} :output "app.wasm"}}}}}}"#
            ),
        )
        .unwrap();
    };
    fs::write(root.join("src/app.cljc"), "(ns app) (defn answer [] 42)").unwrap();
    let contract = |ty: &str| format!("package demo:api; world app {{ export answer: func() -> {ty}; }}");
    project("missing");
    failure(&["-P"], "fetch failed");
    let evil = contract("s8");
    publish("evil", &evil, "substituted");
    project("evil");
    failure(&["-P"], "digest mismatch");

    let (first, second) = (contract("u32"), contract("u64"));
    publish("1", &first, &first);
    project("1");
    success(&cli(&["deps", "lock"]));
    let compile = || {
        success(&cli(&["--locked", "compile"]));
        fs::read(root.join("app.wasm")).unwrap()
    };
    let result = |bytes: &[u8]| {
        let mut resolved = match wit_component::decode(bytes).unwrap() {
            wit_component::DecodedWasm::Component(resolve, world) => {
                resolve.worlds[world].exports.clone().into_iter()
            }
            _ => panic!("expected a component"),
        };
        match resolved.next().unwrap().1 {
            wit_parser::WorldItem::Function(function) => format!("{:?}", function.result),
            _ => panic!("expected a function"),
        }
    };
    let old = compile();
    assert!(result(&old).contains("U32"));
    publish("1", &second, &second);
    assert_eq!(compile(), old);
    success(&cli(&["deps", "update"]));
    assert!(result(&compile()).contains("U64"));

    // Replay without the registry, its client or a writable cache.
    fs::remove_dir_all(root.join("registry")).unwrap();
    fs::remove_file(&oras).unwrap();
    let oci = root.join("cache/oci");
    for entry in fs::read_dir(&oci).unwrap() {
        let entry = entry.unwrap().path();
        if entry.extension().is_some_and(|e| e == "lock") {
            fs::remove_file(entry).unwrap();
        }
    }
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
    };
    mode(&oci, 0o555);
    let replay = cli(&["--offline", "--locked", "deps", "verify"]);
    mode(&oci, 0o755);
    success(&replay);
}

#[test]
fn interchange_example_links_typed_providers_and_rejects_bad_ones() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let example =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/interchange");
    for dir in ["src/demo", "target", "ansi/src/lambdaisland"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for file in ["api.wit", "src/demo/app.cljc", "src/demo/math.cljc"] {
        fs::copy(example.join(file), root.join(file)).unwrap();
    }
    // Replace the network dependency with a local one. Keep every other setting.
    let manifest = fs::read_to_string(example.join("deps.edn")).unwrap();
    let pin = r#":git/sha "76a239f820e8f85790cf5b578ad0f08c8e24cf75""#;
    assert!(manifest.contains(pin));
    fs::write(
        root.join("deps.edn"),
        manifest.replace(pin, r#":local/root "ansi""#),
    )
    .unwrap();
    fs::write(root.join("ansi/deps.edn"), "{}").unwrap();
    fs::write(
        root.join("ansi/src/lambdaisland/ansi.cljc"),
        "(ns lambdaisland.ansi) (defn color-24-bit [[_ x _]] [:rgb 0 x 0])",
    )
    .unwrap();
    // Both foreign fixtures use the scalar ABI, so one shape covers each type.
    let provider = |wit: &str, core: &str| {
        wat::parse_str(format!(
            r#"(component
              (core module $m (func (export "step") (param $x {core}) (result {core})
                local.get $x {core}.const 1 {core}.add))
              (core instance $i (instantiate $m))
              (func (export "step") (param "x" {wit}) (result {wit})
                (canon lift (core func $i "step"))))"#
        ))
        .unwrap()
    };
    for name in ["c", "rust"] {
        fs::write(root.join(format!("target/{name}.wasm")), provider("u32", "i32")).unwrap();
    }
    fs::write(root.join("target/wrong.wasm"), provider("u64", "i64")).unwrap();
    let client = r#"(component
      (import "step" (func $step (param "x" u32) (result u32)))
      (core func $lower (canon lower (func $step)))
      (core module $m
        (import "i" "f" (func $f (param i32) (result i32)))
        (func (export "run") (param i32) (result i32) local.get 0 call $f))
      (core instance $i (instantiate $m (with "i" (instance (export "f" (func $lower))))))
      (func (export "run") (param "x" u32) (result u32) (canon lift (core func $i "run"))))"#;
    fs::write(root.join("target/client.wasm"), wat::parse_str(client).unwrap()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro", "--offline"])
            .args(args)
            .output()
            .unwrap()
    };
    let cli = |args: &[&str]| {
        let output = run(args);
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let fuel = ["--compile-fuel", "1000000000"];
    cli(&["deps", "check"]);
    cli(&[&["compile", "--build", "app"], &fuel[..]].concat());
    for name in ["c", "rust"] {
        let output = format!("target/{name}-app.wasm");
        cli(&["compose", "target/app.wasm", "--build", name, "-o", &output]);
        for (input, expected) in [("41", "42"), ("4294967295", "0")] {
            let linked = ["run", "--build", name, "target/app.wasm", "--invoke", "run", input];
            assert_eq!(cli(&linked), expected, "{name}");
            assert_eq!(cli(&["run", &output, "--invoke", "run", input]), expected, "{name}");
        }
    }
    cli(&[&["compile", "--build", "provider"], &fuel[..]].concat());
    let inverse = "target/inverse.wasm";
    cli(&["-A:inverse", "compose", "target/client.wasm", "--build", "inverse", "-o", inverse]);
    assert_eq!(cli(&["run", inverse, "--invoke", "run", "41"]), "42");

    let delegating = r#"{:suss/components {demo/delegating {:local/root "target/client.wasm"}}
        :suss/builds {:denied {:world :app :providers {"step" {:component demo/delegating :export "run"}}}}}"#;
    for (args, expected) in [
        (&["-A:wrong", "basis"][..], "u64"),
        (
            &["-Sdeps", delegating, "compose", "target/client.wasm", "--build", "denied", "--plan"],
            "missing provider",
        ),
    ] {
        let output = run(args);
        let error = String::from_utf8_lossy(&output.stderr).to_lowercase();
        assert!(!output.status.success(), "{args:?}");
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn source_library_round_trips_through_a_maven_repository() {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let release = root.join("repo/org/example/shapes/1.2.0");
    for dir in [&release, &root.join("app/src")] {
        fs::create_dir_all(dir).unwrap();
    }
    // The layout produced by ordinary Clojure build tools, sources at the root.
    let mut jar = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, text) in [
        (
            "example/shapes.cljc",
            "(ns example.shapes) (defmacro doubled [x] `(* 2 ~x)) (defn area [w h] (* w h))",
        ),
        (
            "example/shapes_test.cljc",
            "(ns example.shapes-test (:require [clojure.test :refer [deftest is]] [example.shapes :as s]))
             (deftest area (is (= 42 (s/area 6 7))) (is (= 42 (s/doubled 21))))",
        ),
        ("example/shapes/data.edn", "{:unit :cm}"),
        ("META-INF/LICENSE", "Example license"),
    ] {
        jar.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        jar.write_all(text.as_bytes()).unwrap();
    }
    let pom = "<project><modelVersion>4.0.0</modelVersion><groupId>org.example</groupId><artifactId>shapes</artifactId><version>1.2.0</version><dependencies><dependency><groupId>org.clojure</groupId><artifactId>clojure</artifactId><version>1.12.0</version></dependency></dependencies></project>";
    let artifacts = [
        ("jar", jar.finish().unwrap().into_inner()),
        ("pom", pom.as_bytes().to_vec()),
    ];
    for (extension, data) in artifacts {
        let file = release.join(format!("shapes-1.2.0.{extension}"));
        fs::write(&file, &data).unwrap();
        let digest = format!("{:x}", Sha256::digest(&data));
        fs::write(file.with_extension(format!("{extension}.sha256")), digest).unwrap();
    }
    let app = root.join("app");
    let url = format!("file://{}", root.join("repo").display());
    fs::write(
        app.join("deps.edn"),
        format!(
            r#"{{:mvn/repos {{"central" {{:url "{url}"}} "clojars" {{:url "{url}"}}}}
                :deps {{org.example/shapes {{:mvn/version "1.2.0"}}}}}}"#
        ),
    )
    .unwrap();
    fs::write(
        app.join("src/app.cljc"),
        "(ns app (:require [example.shapes :as s])) (defn -main [& _] (println (s/doubled (s/area 3 7))))",
    )
    .unwrap();
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&app)
            .env("SUSS_GIT_DIR", root.join("cache"))
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap()
    };
    cli(&["deps", "lock"]);
    assert!(cli(&["deps", "list"]).contains("org.example/shapes 1.2.0"));
    // Replay with the repository gone.
    fs::remove_dir_all(root.join("repo")).unwrap();
    let offline = ["--offline", "--locked"];
    assert_eq!(cli(&[&offline[..], &["-M", "-m", "app"]].concat()).trim(), "42");
    let tests = ["test", "-n", "example.shapes-test", "--compile-fuel", "1000000000"];
    let report = cli(&[&offline[..], &tests].concat());
    assert!(report.contains("Ran 1 tests containing 2 assertions"), "{report}");
}
