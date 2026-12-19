//! Exercise shipped CLI authority through the official filesystem and sockets worlds.
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

struct App(TempDir);

impl App {
    fn compile(example: &str) -> Self {
        let app = Self(tempfile::tempdir().unwrap());
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/wasi")
            .join(example);
        for name in ["app.sus", "api.wit", "deps.sus"] {
            fs::copy(source.join(name), app.0.path().join(name)).unwrap();
        }
        app.build();
        app
    }

    fn build(&self) {
        let output = self
            .command()
            .args(["compile", "--config", "deps.sus"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_suss"));
        cmd.current_dir(self.0.path())
            .env("SUSS_BUILD_DIR", self.0.path().join("cache"));
        cmd
    }

    fn run(&self, grants: &[&str], input: &str) -> u32 {
        let output = self
            .command()
            .arg("run")
            .args(grants)
            .arg("out.wasm")
            .env("SUSS_INPUT", input)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
}

#[test]
fn official_wasi_grants_restrict_files_and_environment() {
    let app = App::compile("filesystem");
    let root = app.0.path();
    fs::create_dir(root.join("data")).unwrap();
    fs::write(root.join("data/input.txt"), [42; 37]).unwrap();
    fs::write(root.join("data/other.txt"), [42; 5]).unwrap();
    fs::write(root.join("outside.txt"), [42; 11]).unwrap();
    let directory = ["--dir", "data::/data"];
    let configured = ["--dir", "data::/data", "--env", "SUSS_INPUT"];
    assert_eq!(app.run(&[], "other.txt"), 0);
    assert_eq!(app.run(&directory, "other.txt"), 37);
    assert_eq!(app.run(&configured, "other.txt"), 5);
    assert_eq!(app.run(&configured, "../outside.txt"), 0);
    // Request write access to the same existing, readable file. The open
    // must fail even though the native process can write to it.
    let source = root.join("app.sus");
    let original = fs::read_to_string(&source).unwrap();
    fs::write(&source, original.replace("#{:read}", "#{:read :write}")).unwrap();
    app.build();
    assert_eq!(app.run(&directory, "other.txt"), 0);
    for (mapping, expected) in [
        ("bad", "HOST::/GUEST"),
        ("missing::/data", "Cannot preopen"),
    ] {
        let output = app
            .command()
            .args(["run", "--dir", mapping, "out.wasm"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
    }
}

#[test]
fn official_wasi_grants_bind_only_on_loopback() {
    let app = App::compile("sockets");
    assert_eq!(app.run(&[], ""), 0);
    let port = app.run(&["--allow-loopback"], "");
    assert!((1..=65535).contains(&port), "bound port {port}");
}
