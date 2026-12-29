//! Lifecycle, limits and host authority of foreign runtime providers.
use super::{Command, success};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

/// `step` traps on 0, never returns on 1 and grows a table until refused on 2,
/// returning how often it grew. `drops` opens a resource owned by
/// another provider, drops it and returns how many that provider has closed.
const STEP: &str = r#"(component
  (import "store" (instance $s
    (export "handle" (type $h (sub resource)))
    (export "open" (func (result (own $h))))
    (export "closed" (func (result u32)))))
  (alias export $s "handle" (type $h))
  (alias export $s "open" (func $open))
  (alias export $s "closed" (func $closed))
  (core func $o (canon lower (func $open)))
  (core func $c (canon lower (func $closed)))
  (core func $d (canon resource.drop $h))
  (core module $m
    (import "s" "open" (func $o (result i32)))
    (import "s" "closed" (func $c (result i32)))
    (import "s" "drop" (func $d (param i32)))
    (table $t 1 funcref) (table $capped 1 2 funcref) (table $wide i64 1 funcref) (global $n (mut i32) (i32.const 0))
    (func (export "step") (param i32) (result i32)
      local.get 0 i32.const 2 i32.eq if
        ;; Refused by its own maximum, so this must not use up the total.
        (loop $refused ref.null func i32.const 4000000 table.grow $capped drop
          global.get $n i32.const 1 i32.add global.set $n
          global.get $n i32.const 5 i32.lt_u br_if $refused)
        i32.const 0 global.set $n
        ;; An overflowing size fails without a limit check. It refunds nothing.
        (loop $more ref.null func i64.const -1 table.grow $wide drop
          ref.null func i32.const 4000000 table.grow $t i32.const -1 i32.ne
          if global.get $n i32.const 1 i32.add global.set $n br $more end)
        global.get $n return
      end
      local.get 0 i32.eqz if unreachable end
      local.get 0 i32.const 1 i32.eq if (loop br 0) end
      local.get 0 i32.const 1 i32.add)
    (func (export "drops") (result i32) call $o call $d call $c))
  (core instance $i (instantiate $m (with "s" (instance (export "open" (func $o)) (export "closed" (func $c)) (export "drop" (func $d))))))
  (func (export "step") (param "x" u32) (result u32) (canon lift (core func $i "step")))
  (func (export "drops") (result u32) (canon lift (core func $i "drops"))))"#;
const STORE: &str = r#"(component
  (core module $s (global $n (mut i32) (i32.const 0))
    (func (export "dtor") (param i32) global.get $n i32.const 1 i32.add global.set $n)
    (func (export "closed") (result i32) global.get $n))
  (core instance $s (instantiate $s))
  (type $h (resource (rep i32) (dtor (core func $s "dtor"))))
  (core func $new (canon resource.new $h))
  (core module $m (import "h" "new" (func $new (param i32) (result i32)))
    (func (export "open") (result i32) i32.const 7 call $new))
  (core instance $m (instantiate $m (with "h" (instance (export "new" (func $new))))))
  (func $open (result (own $h)) (canon lift (core func $m "open")))
  (func $closed (result u32) (canon lift (core func $s "closed")))
  (component $shim
    (import "h" (type $h (sub resource)))
    (import "open" (func $o (result (own $h))))
    (import "closed" (func $c (result u32)))
    (export $e "handle" (type $h))
    (export "open" (func $o) (func (result (own $e))))
    (export "closed" (func $c)))
  (instance $x (instantiate $shim (with "h" (type $h)) (with "open" (func $open)) (with "closed" (func $closed))))
  (export "store" (instance $x)))"#;
/// Returns the number of environment variables the host shows it.
const ENVIRONMENT: &str = r#"(component
  (import "wasi:cli/environment@0.2.6" (instance $e
    (export "get-environment" (func (result (list (tuple string string)))))))
  (alias export $e "get-environment" (func $g))
  (core module $mem (memory (export "memory") 4) (global $p (mut i32) (i32.const 1024))
    (func (export "realloc") (param i32 i32 i32 i32) (result i32)
      global.get $p local.get 3 i32.add i32.const 7 i32.add i32.const -8 i32.and global.get $p local.set 0 global.set $p local.get 0))
  (core instance $mem (instantiate $mem))
  (alias core export $mem "memory" (core memory $memory))
  (core func $g (canon lower (func $g) (memory $memory) (realloc (core func $mem "realloc"))))
  (core module $m (import "e" "g" (func $g (param i32))) (import "e" "memory" (memory 4))
    (func (export "granted") (result i32) i32.const 16 call $g i32.const 20 i32.load))
  (core instance $m (instantiate $m (with "e" (instance (export "g" (func $g)) (export "memory" (memory $memory))))))
  (func (export "granted") (result u32) (canon lift (core func $m "granted"))))"#;
const PURE: &str = r#"(component
  (core module $m (func (export "granted") (result i32) i32.const 0))
  (core instance $i (instantiate $m))
  (func (export "granted") (result u32) (canon lift (core func $i "granted"))))"#;
const APPLICATION: &str = r#"(component
  (import "step" (func $s (param "x" u32) (result u32)))
  (import "drops" (func $d (result u32)))
  (import "granted" (func $g (result u32)))
  (core func $g (canon lower (func $g)))
  (core module $m (import "i" "g" (func $g (result i32))) (func (export "run") (result i32) call $g))
  (core instance $i (instantiate $m (with "i" (instance (export "g" (func $g))))))
  (func (export "run") (result u32) (canon lift (core func $i "run"))))"#;

fn project(root: &Path) {
    fs::create_dir(root.join("src")).unwrap();
    for (name, source) in [
        ("step", STEP),
        ("store", STORE),
        ("env", ENVIRONMENT),
        ("pure", PURE),
        ("app", APPLICATION),
    ] {
        let bytes = wat::parse_str(source).unwrap();
        fs::write(root.join(name).with_extension("wasm"), bytes).unwrap();
    }
    fs::write(
        root.join("api.wit"),
        "package demo:api; world app {
           import step: func(x: u32) -> u32;
           import drops: func() -> u32;
           import granted: func() -> u32;
           export run: func() -> u32; }",
    )
    .unwrap();
    let build = |name: &str, granted: &str, target: &str| {
        r#":NAME {:wit "api.wit" :bindings demo.host :namespace app TARGET
            :output "NAME.out" :exports {"run" app/run}
            :providers {"step" {:component demo/step} "drops" {:component demo/step}
                        "granted" {:component GRANTED}}}
        "#
        .replace("NAME", name)
        .replace("GRANTED", granted)
        .replace("TARGET", target)
    };
    let builds = [
        build("live", "demo/pure", ""),
        build("app", "demo/env", ""),
        build("bare", "demo/undeclared", ""),
        build("web", "demo/pure", ":target :browser"),
    ];
    let manifest = r#"
      {:suss/components
        {demo/step {:local/root "step.wasm" :providers {"store" {:component demo/store}}}
         demo/store {:local/root "store.wasm"}
         demo/pure {:local/root "pure.wasm"}
         demo/env {:local/root "env.wasm" :host-imports ["wasi:cli/environment@0.2.6"]}
         demo/undeclared {:local/root "env.wasm"}}
       :suss/builds {BUILDS}}"#;
    fs::write(
        root.join("deps.edn"),
        manifest.replace("BUILDS", &builds.concat()),
    )
    .unwrap();
}

fn cli(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_suss"));
    command
        .current_dir(root)
        .env("SUSS_TEST_GRANT", "visible")
        .args(["-Srepro", "--offline"])
        .args(args);
    command
}

#[test]
fn provider_host_requirements_need_a_declaration_and_an_explicit_grant() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let run = |build: &str, grants: &[&str]| {
        let mut args = vec!["run", "--build", build];
        args.extend(grants);
        args.extend(["app.wasm", "--invoke", "run"]);
        cli(root, &args).output().unwrap()
    };
    for (grants, visible) in [(&[][..], "0"), (&["--env", "SUSS_TEST_GRANT"], "1")] {
        let output = run("app", grants);
        success(&output);
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), visible);
    }
    for (output, expected) in [
        (
            run("bare", &["--env", "SUSS_TEST_GRANT"]),
            "@application.granted -> demo/undeclared.granted",
        ),
        (
            cli(root, &["test", "--build", "app"]).output().unwrap(),
            "denied in live sessions",
        ),
        (
            cli(root, &["check", "--build", "web"]).output().unwrap(),
            "browser targets cannot link :providers for \"drops\", \"granted\", \"step\"",
        ),
    ] {
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && errors.contains(expected),
            "{errors}"
        );
    }
    assert!(!root.join("web.out").exists());
}

#[test]
fn browser_builds_leave_declared_host_imports_to_initialize() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    fs::write(
        root.join("src/app.cljc"),
        "(ns app (:require [demo.host :as h])) (defn run [] (h/step 41))",
    )
    .unwrap();
    let configure = |policy: &str| {
        let manifest = r#"{:suss/builds
          {:web {:wit "api.wit" :bindings demo.host :namespace app :target :browser
                 :output "web.out" :exports {"run" app/run} POLICY}}}"#;
        fs::write(root.join("deps.edn"), manifest.replace("POLICY", policy)).unwrap();
    };
    let fails = |args: &[&str], expected: &str| {
        let output = cli(root, args).output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && errors.contains(expected),
            "{args:?}: {errors}"
        );
        assert!(!root.join("web.out").exists() && !root.join("app.out").exists());
    };
    // The target override meets the providers of the native build.
    fails(
        &["compile", "--build", "app", "--target", "browser"],
        ":app: browser targets cannot link :providers for \"drops\", \"granted\", \"step\"",
    );
    let all = r#":host-imports ["step" "drops" "granted"]"#;
    configure(&format!(r#"{all} :required-imports ["absent"]"#));
    fails(&["check", "--build", "web"], "omitted mandatory import absent");
    configure(r#":host-imports ["drops"]"#);
    fails(&["compile"], "browser import granted is missing from :host-imports");
    configure(&format!(r#"{all} :required-imports ["step"]"#));
    success(&cli(root, &["check", "--build", "web"]).output().unwrap());
    // The policy also applies when every named build is compiled.
    success(&cli(root, &["compile"]).output().unwrap());
    let package = fs::read(root.join("web.out/suss-package.json")).unwrap();
    let package: serde_json::Value = serde_json::from_slice(&package).unwrap();
    assert!(package["imports"].to_string().contains("step"), "{package}");
    // An interface with async functions, with the target from the command line.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/browser/package/async");
    for file in ["app.sus", "api.wit"] {
        fs::copy(fixture.join(file), root.join(file)).unwrap();
    }
    fs::write(
        root.join("deps.edn"),
        r#"{:paths ["."] :suss/builds {:async
          {:wit "api.wit" :wit-world "app" :namespace app :output "async.out"
           :imports {"suss:browser-fixture/host@1.0.0#increment" host/increment
                     "suss:browser-fixture/host@1.0.0#echo" host/echo
                     "suss:browser-fixture/host@1.0.0#check" host/check}
           :exports {"run" app/run "roundtrip" app/roundtrip "probe" app/probe}
           :host-imports ["suss:browser-fixture/host@1.0.0"]}}}"#,
    )
    .unwrap();
    let args = ["compile", "--build", "async", "--target", "browser"];
    success(&cli(root, &args).output().unwrap());
    assert!(root.join("async.out/index.js").is_file());
}

#[cfg(unix)]
#[test]
fn live_providers_drop_resources_report_traps_and_stop_on_interrupt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let mut child = cli(
        root,
        &["repl", "--build", "live", "--fuel", "100000000000000"],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let (send, lines) = std::sync::mpsc::channel();
    let streams: [Box<dyn std::io::Read + Send>; 2] = [
        Box::new(child.stdout.take().unwrap()),
        Box::new(child.stderr.take().unwrap()),
    ];
    for stream in streams {
        let send = send.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
    }
    let mut input = child.stdin.take().unwrap();
    let mut evaluate = |form: &str, expected: &str, signal: Option<i32>| {
        writeln!(input, "{form}").unwrap();
        let deadline = Instant::now() + Duration::from_secs(300);
        let mut seen = String::new();
        while Instant::now() < deadline {
            if let Ok(line) = lines.recv_timeout(Duration::from_millis(500)) {
                seen += &line;
                if line.contains(expected) {
                    return seen;
                }
            } else if let Some(process) = signal {
                // Repeat in case the first signal precedes the guest call.
                unsafe { nix::libc::kill(process, nix::libc::SIGINT) };
            }
        }
        let _ = Command::new("kill").arg(child.id().to_string()).status();
        panic!("{form} did not report {expected}: {seen}");
    };
    let process = child.id() as i32;
    let load = "(require 'demo.host)\n:loaded";
    evaluate(load, ":loaded", None);
    evaluate("[:drops (demo.host/drops)]", "[:drops 1]", None);
    evaluate("[:drops (demo.host/drops)]", "[:drops 2]", None);
    evaluate("(demo.host/step -1)", "x is not a valid u32", None);
    evaluate("[:step (demo.host/step 5)]", "[:step 6]", None);
    // As in a packaged component, refused arguments can be caught.
    for argument in ["4294967296", "\"x\"", "nil", "5N", "1.5"] {
        let call = format!(
            "(try (demo.host/step {argument}) (catch :default e [:caught (ex-message e)]))"
        );
        let error = evaluate(&call, ":caught", None);
        assert!(
            error.contains("demo.host/step -> demo/step.step (")
                && error.contains("x is not a valid u32"),
            "{error}"
        );
    }
    // 256 MiB covers four growths of 4 million 16-byte elements.
    evaluate("[:grown (demo.host/step 2)]", "[:grown 4]", None);
    let trap = evaluate("(demo.host/step 0)", "unreachable", None);
    assert!(
        trap.contains("demo.host/step -> demo/step.step ("),
        "{trap}"
    );
    evaluate("(demo.host/step 5)", "Reset the session", None);
    // Reset replaces every instance in the graph, including the resource owner.
    evaluate(&format!(":reset\n{load}"), ":loaded", None);
    evaluate("[:drops (demo.host/drops)]", "[:drops 1]", None);
    evaluate("(demo.host/step 1)", "Interrupted", Some(process));
    evaluate("(demo.host/step 5)", "Reset the session", None);
    evaluate("[:sum (+ 40 2)]", "[:sum 42]", None);
    evaluate(&format!(":reset\n{load}"), ":loaded", None);
    evaluate("[:step (demo.host/step 5)]", "[:step 6]", None);
    drop(evaluate);
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn nrepl_sessions_call_live_providers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let mut server = cli(root, &["nrepl", "--build", "live"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(300);
    let port = loop {
        match fs::read_to_string(root.join(".nrepl-port")) {
            Ok(port) if !port.is_empty() => break port,
            _ if Instant::now() > deadline => panic!("no server"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let mut socket = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(300)))
        .unwrap();
    for (code, expected) in [
        ("(require 'demo.host)", "5:value3:nil"),
        ("[(demo.host/step 5) (demo.host/drops)]", "5:value5:[6 1]"),
        ("(demo.host/step -1)", "x is not a valid u32"),
    ] {
        write!(socket, "d4:code{}:{code}2:op4:evale", code.len()).unwrap();
        let mut reply = String::new();
        while !reply.contains("6:status") {
            let mut bytes = [0; 4096];
            let count = std::io::Read::read(&mut socket, &mut bytes).unwrap();
            assert_ne!(count, 0, "{reply}");
            reply += &String::from_utf8_lossy(&bytes[..count]);
        }
        assert!(reply.contains(expected), "{code}: {reply}");
    }
    unsafe { nix::libc::kill(server.id() as i32, nix::libc::SIGTERM) };
    assert!(server.wait().unwrap().success());
}
