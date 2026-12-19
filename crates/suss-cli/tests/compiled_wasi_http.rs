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
