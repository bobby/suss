//! Compile configured host authority through the actual file/namespace/project CLI.
use std::{path::Path, process::Command, sync::OnceLock};
use wasmtime::{
    Config, Engine, Store, StoreContextMut,
    component::{Component, Linker},
};

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    })
}
fn execute(path: &Path, expected: i64) {
    let component = Component::from_file(engine(), path).unwrap();
    assert_eq!(component.component_type().imports(engine()).count(), 2);
    let mut linker = Linker::new(engine());
    linker
        .root()
        .func_wrap("left", |_: StoreContextMut<'_, ()>, (x,): (i64,)| {
            Ok((x + 1,))
        })
        .unwrap();
    linker
        .root()
        .func_wrap("right", |_: StoreContextMut<'_, ()>, (x,): (i64,)| {
            Ok((x + 100,))
        })
        .unwrap();
    let mut store = Store::new(engine(), ());
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let run = instance
        .get_typed_func::<(i64,), (i64,)>(&mut store, "run")
        .unwrap();
    assert_eq!(run.call(&mut store, (41,)).unwrap().0, expected);
}

#[test]
fn cli_import_flags_and_project_configuration_select_providers_and_invalidate_cached_authority() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("src/app.sus"),
        "(ns app) (defn run [x] (host/step x))",
    )
    .unwrap();
    std::fs::write(root.path().join("api.wit"), "package test:cli-imports; world api { import left: func(x: s64) -> s64; import right: func(x: s64) -> s64; export run: func(x: s64) -> s64; }").unwrap();
    for mode in ["file", "namespace", "project"] {
        for (left, right, expected) in [
            ("host/step", "host/spare", 42),
            ("host/spare", "host/step", 141),
        ] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_suss"));
            command
                .current_dir(root.path())
                .env("SUSS_BUILD_DIR", root.path().join("cache"))
                .arg("compile");
            let output = format!("{mode}.wasm");
            if mode == "project" {
                let config = format!(
                    "{{:src-paths [\"src\"] :worlds {{:app {{:namespace app :wit \"api.wit\" :wit-world \"api\" :imports {{\"left\" {left} \"right\" {right}}} :exports {{\"run\" app/run}} :output \"{output}\"}}}}}}"
                );
                std::fs::write(root.path().join("deps.sus"), config).unwrap();
                command.args(["--config", "deps.sus"]);
            } else {
                if mode == "file" {
                    command.arg("src/app.sus");
                } else {
                    command.args(["-n", "app"]);
                }
                command.args([
                    "--src",
                    "src",
                    "-w",
                    "api.wit",
                    "--wit-world",
                    "api",
                    "--export",
                    "run=app/run",
                    "--import",
                    &format!("left={left}"),
                    "--import",
                    &format!("right={right}"),
                    "-o",
                    &output,
                ]);
            }
            let result = command.output().unwrap();
            assert!(
                result.status.success(),
                "{mode}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            execute(&root.path().join(output), expected);
        }
    }
}

#[test]
fn official_wasi_application_resumes_timer_and_observes_arguments_and_random_bytes() {
    let root = tempfile::tempdir().unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/wasi/clock");
    for file in ["app.sus", "api.wit", "deps.sus"] {
        std::fs::copy(example.join(file), root.path().join(file)).unwrap();
    }
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .env("SUSS_BUILD_DIR", root.path().join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    let build = || invoke(&["compile", "--config", "deps.sus"]);
    let output = build();
    assert!(output.status.success(), "{output:?}");
    for (argument, expected) in [("short", "4"), ("normal", "16")] {
        let output = invoke(&["run", "clock.wasm", argument]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
    }

    let config = root.path().join("deps.sus");
    let original = std::fs::read_to_string(&config).unwrap();
    let wait = "\"wasi:clocks/monotonic-clock@0.3.1#wait-for\" host/wait-for";
    std::fs::write(&config, original.replace(wait, "")).unwrap();
    let output = build();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("mapping"),
        "{output:?}"
    );

    std::fs::write(&config, original).unwrap();
    let wit = root.path().join("api.wit");
    let text = std::fs::read_to_string(&wit).unwrap();
    std::fs::write(
        &wit,
        text.replace("environment@0.3.1", "environment@0.3.99"),
    )
    .unwrap();
    let output = build();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("wasi:cli@0.3.99"),
        "{output:?}"
    );
}

#[test]
fn synchronous_export_importing_wasi_monotonic_clock_runs_through_cli() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("api.wit"),
        "package example:bench;\nworld api {\n  import wasi:clocks/monotonic-clock@0.3.1;\n  export run: func() -> string;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("app.sus"),
        "(ns app (:require [host]))\n(defn run []\n  (let [t (host/now) s (reduce + (range 1024))]\n    (str \"samples \" s \" \" (- (host/now) t))))\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("deps.sus"),
        r#"{:src-paths ["."]
 :worlds
 {:clock
  {:namespace app
   :wit "api.wit"
   :wit-world "api"
   :imports {"wasi:clocks/monotonic-clock@0.3.1#now" host/now
             "wasi:clocks/monotonic-clock@0.3.1#get-resolution" host/resolution
             "wasi:clocks/monotonic-clock@0.3.1#wait-for" host/wait-for
             "wasi:clocks/monotonic-clock@0.3.1#wait-until" host/wait-until}
   :exports {"run" app/run}
   :output "clock.wasm"}}}
"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path())
            .env("SUSS_BUILD_DIR", root.path().join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    let output = invoke(&["compile", "--config", "deps.sus"]);
    assert!(output.status.success(), "{output:?}");
    let output = invoke(&["run", "clock.wasm", "--invoke", "run"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let parts: Vec<&str> = stdout.trim().split_whitespace().collect();
    assert_eq!(parts.len(), 3, "unexpected output: {stdout:?}");
    assert_eq!(parts[0], "samples");
    assert_eq!(parts[1], "523776");
    let elapsed: i64 = parts[2]
        .parse()
        .unwrap_or_else(|e| panic!("{stdout:?}: {e}"));
    assert!(
        elapsed >= 0,
        "expected nonnegative elapsed ns, got {elapsed}"
    );
}

#[test]
fn doctor_links_every_stable_official_world_and_identifies_optional_timezone() {
    let root = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root.path())
        .env("SUSS_WASM_OPT", root.path().join("wasm-opt"))
        .args(["--no-cache", "doctor"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report = std::str::from_utf8(&output.stdout).unwrap();
    assert!(report.contains("Optional Binaryen unavailable"), "{report}");
    assert!(
        report.contains("export SUSS_WASM_OPT=") && report.contains("wasm-merge"),
        "{report}"
    );
    for world in [
        "cli/command",
        "cli/imports",
        "clocks/imports",
        "filesystem/imports",
        "random/imports",
        "sockets/imports",
        "http/service",
        "http/middleware",
    ] {
        let expected = format!("Linked wasi:{world}@0.3.1 (");
        assert_eq!(report.matches(&expected).count(), 1, "{report}");
    }
    assert!(
        report.contains("Unsupported optional wasi:clocks/timezone@0.3.1"),
        "{report}"
    );
    assert!(root.path().read_dir().unwrap().next().is_none());
}

#[test]
fn generated_wit_bindings_feed_project_initializers_and_editor_checks() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("src/app.cljc"),
        "(ns app (:require [host :as h])) (def start (h/step 41)) (defn run [x] start)",
    )
    .unwrap();
    fs::write(root.join("api.wit"), "package test:cli-imports; world api { import left: func(x: s64) -> s64; import right: func(x: s64) -> s64; export run: func(x: s64) -> s64; }").unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/wit {demo/api {:local/root "api.wit"}}
       :suss/worlds {:app {:namespace app :wit demo/api :wit-world "api" :bindings host
                            :imports {"left" host/step} :exports {"run" app/run}
                            :output "app.wasm"}}}"#,
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let mut bind = vec![
        "wit",
        "bind",
        "--package",
        "demo/api",
        "--world",
        "api",
        "--namespace",
        "host",
        "--rename",
        "left=host/step",
        "-o",
        "view.edn",
    ];
    let original = fs::read_to_string(root.join("deps.edn")).unwrap();
    fs::write(
        root.join("deps.edn"),
        original.replace(r#":exports {"run" app/run}"#, ""),
    )
    .unwrap();
    let alias = cli(&[
        "-Sdeps",
        r#"{:aliases {:dev {:suss/worlds {:app {:wit demo/api :wit-world "api" :bindings other}}}}}"#,
        "-A:dev",
        "wit",
        "complete",
        "--world",
        "app",
        "other/",
    ]);
    assert!(alias.status.success(), "{alias:?}");
    assert!(String::from_utf8_lossy(&alias.stdout).contains("other/left"));
    let inspected = cli(&["wit", "inspect", "api.wit"]);
    assert!(inspected.status.success(), "{inspected:?}");
    assert!(String::from_utf8_lossy(&inspected.stdout).contains("defn run"));
    assert!(String::from_utf8_lossy(&cli(&["check"]).stderr).contains("missing :exports"));
    let first = cli(&bind);
    fs::write(root.join("deps.edn"), original).unwrap();
    assert!(first.status.success(), "{first:?}");
    bind.push("--check");
    assert!(cli(&bind).status.success());
    let view = fs::read_to_string(root.join("view.edn")).unwrap();
    assert!(view.contains("host/step") && view.contains("host/right"));
    let completion = cli(&["wit", "complete", "--world", "app", "host/st"]);
    assert!(completion.status.success(), "{completion:?}");
    let candidates = String::from_utf8(completion.stdout).unwrap();
    assert!(candidates.contains("host/step") && !candidates.contains("host/right"));
    let index = cli(&["analyze", "-n", "app", "--world", "app", "--index", "json"]);
    assert!(index.status.success(), "{index:?}");
    let doc: serde_json::Value = serde_json::from_slice(&index.stdout).unwrap();
    assert!(doc["bindings"].as_array().unwrap().iter().any(|b|
        b["namespace"] == "host" && b["name"] == "step" && b["import"] == "left"
        && b["wit"].as_str().unwrap().ends_with("api.wit")));
    let analysis = cli(&["analyze", "-n", "app", "--world", "app"]);
    assert!(
        analysis.status.success(),
        "{}",
        String::from_utf8_lossy(&analysis.stderr)
    );
    assert!(String::from_utf8_lossy(&analysis.stdout).contains(":suss/wit-imports"));
    let result = cli(&["compile"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    execute(&root.join("app.wasm"), 42);
    let inspect = cli(&["wit", "inspect", "app.wasm"]);
    assert!(inspect.status.success(), "{inspect:?}");
    assert!(String::from_utf8_lossy(&inspect.stdout).contains("host/left"));
    fs::write(root.join("src/host.cljc"), "(ns host) (defn step [x] x)").unwrap();
    let shadow = cli(&["check"]);
    assert!(!shadow.status.success());
    assert!(
        String::from_utf8_lossy(&shadow.stderr).contains("owned by a source module"),
        "{shadow:?}"
    );
    fs::write(root.join("view.edn"), "user edits").unwrap();
    assert!(!cli(&bind).status.success());
    bind.pop();
    assert!(!cli(&bind).status.success());
    assert_eq!(
        fs::read_to_string(root.join("view.edn")).unwrap(),
        "user edits"
    );
}

fn generated_component(engine: &Engine, world: &str, source: &str) -> Component {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/app.cljc"), source).unwrap();
    fs::write(
        root.join("api.wit"),
        format!("package test:generated; world api {{ {world} }}"),
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"{:suss/worlds {:app {:namespace app :wit "api.wit"
        :bindings host :exports {"run" app/run} :output "app.wasm"}}}"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["-Srepro", "compile"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Component::from_file(engine, root.join("app.wasm")).unwrap()
}

#[test]
fn generated_wit_bindings_round_trip_async_data() {
    use wasmtime::component::Val;
    let engine = suss_test_support::async_component_engine();
    let component = generated_component(
        engine,
        r#"
      flags rights { read, write }
      variant choice { empty, pair(tuple<s8,u64>) }
      record packet { access: rights, values: list<option<result<choice,string>>> }
      import exchange: async func(value: packet) -> packet;
      export run: async func(value: packet) -> packet;
    "#,
        r#"(ns app (:require [host] [suss.async])
              (:require-macros [suss.async :refer [future await]]))
           (defn run [packet] (future (await (host/exchange packet))))"#,
    );
    let packet = Val::Record(vec![
        (
            "access".into(),
            Val::Flags(vec!["read".into(), "write".into()]),
        ),
        (
            "values".into(),
            Val::List(vec![
                Val::Option(None),
                Val::Option(Some(Box::new(Val::Result(Err(Some(Box::new(
                    Val::String("error".into()),
                ))))))),
                Val::Option(Some(Box::new(Val::Result(Ok(Some(Box::new(
                    Val::Variant(
                        "pair".into(),
                        Some(Box::new(Val::Tuple(vec![
                            Val::S8(i8::MIN),
                            Val::U64(u64::MAX),
                        ]))),
                    ),
                ))))))),
            ]),
        ),
    ]);
    let expected = packet.clone();
    let mut linker = Linker::<()>::new(engine);
    linker
        .root()
        .func_new_concurrent("exchange", move |_, _, params, results| {
            assert_eq!(params, std::slice::from_ref(&expected));
            Box::pin(async move {
                tokio::task::yield_now().await;
                results[0] = params[0].clone();
                Ok(())
            })
        })
        .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut store = Store::new(engine, ());
            store.set_fuel(100_000_000).unwrap();
            let instance = linker
                .instantiate_async(&mut store, &component)
                .await
                .unwrap();
            let run = instance.get_func(&mut store, "run").unwrap();
            let mut output = [Val::Bool(false)];
            store
                .run_concurrent(async |accessor| {
                    run.call_concurrent(accessor, std::slice::from_ref(&packet), &mut output)
                        .await
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(output, [packet]);
        });
}

#[test]
fn generated_wit_bindings_release_imported_resources() {
    use wasmtime::component::{Resource, ResourceType};
    struct Counter;
    let engine = suss_test_support::resource_engine();
    let component = generated_component(
        engine,
        r#"
        import storage: interface {
            resource counter { constructor(value: u32); read: func() -> u32; }
        }
        export run: func(value: u32) -> u32;
    "#,
        r#"(ns app (:require [host.storage.counter :as c]))
           (defn run [value]
             (let [handle (c/make value) answer (c/read handle)]
               (suss.resource/close! handle) answer))"#,
    );
    let mut linker = Linker::<Vec<u32>>::new(engine);
    let mut storage = linker.instance("storage").unwrap();
    storage
        .resource(
            "counter",
            ResourceType::host::<Counter>(),
            |mut store, rep| {
                store.data_mut().push(rep);
                Ok(())
            },
        )
        .unwrap();
    storage
        .func_wrap("[constructor]counter", |_, (value,): (u32,)| {
            Ok((Resource::<Counter>::new_own(value),))
        })
        .unwrap();
    storage
        .func_wrap(
            "[method]counter.read",
            |_, (counter,): (Resource<Counter>,)| Ok((counter.rep(),)),
        )
        .unwrap();
    let mut store = Store::new(engine, vec![]);
    store.set_fuel(100_000_000).unwrap();
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let run = instance
        .get_typed_func::<(u32,), (u32,)>(&mut store, "run")
        .unwrap();
    for value in [42, 77] {
        assert_eq!(run.call(&mut store, (value,)).unwrap(), (value,));
    }
    assert_eq!(store.data(), &[42, 77]);
}
