//! Official service and middleware worlds through the shipped command line.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

#[test]
fn official_http_service_and_middleware_forward_owned_requests_and_response_bodies() {
    let root = tempfile::tempdir().unwrap();
    let run = |example: &str, args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.path().join(example))
            .env("SUSS_BUILD_DIR", root.path().join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    for world in ["service", "middleware"] {
        let dir = root.path().join(world);
        fs::create_dir(&dir).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/wasi")
            .join(world);
        for file in ["api.wit", "deps.sus", "app.sus"] {
            fs::copy(source.join(file), dir.join(file)).unwrap();
        }
        let output = run(world, &["compile", "--config", "deps.sus"]);
        assert!(output.status.success(), "{world}: {output:?}");
    }
    let get = |path: &str, middleware: bool| {
        if middleware {
            run(
                "middleware",
                &[
                    "run",
                    "--http",
                    path,
                    "--next",
                    "../service/service.wasm",
                    "middleware.wasm",
                ],
            )
        } else {
            run("service", &["run", "--http", path, "service.wasm"])
        }
    };
    for (path, middleware, expected) in [
        ("/hello", false, "HTTP 200 OK\nhello\n"),
        ("/hello", true, "HTTP 202 Accepted\nhello\n"),
        ("/unknown", true, "HTTP 404 Not Found\nmissing\n"),
    ] {
        let output = get(path, middleware);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
    for (output, diagnostic) in [
        (get("/outbound", false), "HTTP request denied"),
        (
            run("middleware", &["run", "--http", "/", "middleware.wasm"]),
            "--next",
        ),
        (run("service", &["run", "service.wasm"]), "--http"),
        (get("invalid", false), "absolute request path"),
    ] {
        assert!(!output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "{output:?}"
        );
    }
}

#[test]
fn http_service_streams_response_bodies_longer_than_16_bytes() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("service");
    fs::create_dir(&dir).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/wasi/service");
    for file in ["api.wit", "deps.sus"] {
        fs::copy(source.join(file), dir.join(file)).unwrap();
    }
    // Build 256-byte and 1024-byte ASCII payloads ("0123456789abcdef" repeated)
    // and return them over wasi:http/service@0.3.1 via suss.wit.stream/write.
    fs::write(
        dir.join("app.sus"),
        r#"(ns app
  (:require [suss.async] [suss.result :as result] [request] [response] [fields] [client])
  (:require-macros [suss.async :refer [future]]))

(defn no-trailers []
  (let [none (result/ok nil)]
    (first (suss.wit.future/write
             "result<option<own<wasi:http/types@0.3.1#fields>>,wasi:http/types@0.3.1#error-code>"
             none none))))

(defn make-bytes [n]
  (let [digits [48 49 50 51 52 53 54 55 56 57 97 98 99 100 101 102]]
    (loop [i 0 out []]
      (if (< i n)
        (recur (inc i) (conj out (nth digits (rem i 16))))
        out))))

(defn handle [req]
  (future
    (let [path (request/get-path-with-query req)
          _ (suss.resource/close! req)
          n (if (= path "/1024") 1024 256)
          [body _writer] (suss.wit.stream/write "u8" (make-bytes n))
          [res sent] (response/new (fields/make) body (no-trailers))]
      (suss.resource/close! sent)
      (result/ok res))))
"#,
    )
    .unwrap();

    let run = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(&dir)
            .env("SUSS_BUILD_DIR", root.path().join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    let compile = run(&["compile", "--config", "deps.sus"]);
    assert!(compile.status.success(), "compile failed: {compile:?}");

    for (path, repeats) in [("/256", 16), ("/1024", 64)] {
        let out = run(&["run", "--http", path, "service.wasm"]);
        assert!(out.status.success(), "{path} failed: {out:?}");
        let expected_body = "0123456789abcdef".repeat(repeats);
        let expected = format!("HTTP 200 OK\n{expected_body}");
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    }
}

#[test]
fn wasi_shorthand_rejects_non_wasi_callables() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("app.sus"), "(ns app) (defn run [] 1)").unwrap();
    fs::write(
        dir.join("deps.sus"),
        r#"{:src-paths ["."] :worlds {:app {:namespace app :wit "api.wit"
            :imports :wasi :exports {"run" app/run} :output "app.wasm"}}}"#,
    ).unwrap();
    for import in ["import ping: func();", "import host: interface { ping: func(); }"] {
        fs::write(
            dir.join("api.wit"),
            format!("package example:app; world api {{ {import} export run: func() -> s64; }}"),
        ).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(dir)
            .args(["--no-cache", "check"])
            .output().unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("use an explicit import map"), "{error}");
    }
}
