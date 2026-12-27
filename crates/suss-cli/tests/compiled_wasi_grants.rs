//! Exercise shipped CLI authority through the official filesystem and sockets worlds.
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

struct App(TempDir);

impl App {
    fn compile(example: &str) -> Self {
        Self::compile_source(example, "app.sus")
    }

    fn compile_source(example: &str, entry: &str) -> Self {
        let app = Self(tempfile::tempdir().unwrap());
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/wasi")
            .join(example);
        fs::copy(source.join(entry), app.0.path().join("app.sus")).unwrap();
        for name in ["api.wit", "deps.sus"] {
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

#[test]
fn text_io_uses_granted_paths_and_checks_stream_completion() {
    let app = App::compile_source("filesystem", "text-io.sus");
    let root = app.0.path();
    let bytes = fs::read(root.join("out.wasm")).unwrap();
    let mut imports = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::ComponentImportSection(section) = payload.unwrap() {
            for import in section {
                imports.push(import.unwrap().name.name);
            }
        }
    }
    assert!(imports.iter().any(|name| name.starts_with("wasi:filesystem/preopens")), "{imports:?}");
    let data = root.join("data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("cancel.txt"), "cancel this read").unwrap();
    fs::write(data.join("empty.txt"), "").unwrap();
    // The four-byte scalar straddles the 16-byte stream read boundary.
    fs::write(data.join("input.txt"), "123456789012345🙂λ中").unwrap();
    fs::write(data.join("bad.txt"), [0xf0, 0x9f, 0x81]).unwrap();
    fs::write(data.join("output.txt"), "original content").unwrap();
    fs::write(root.join("outside.txt"), "secret").unwrap();
    let ro = ["--dir", "data::/data", "--env", "SUSS_INPUT"];
    let rw = ["--dir-rw", "data::/data", "--env", "SUSS_INPUT"];
    assert_eq!(app.run(&[], "input.txt"), 0);
    assert_eq!(app.run(&ro, "input.txt"), 19);
    assert_eq!(app.run(&ro, "empty.txt"), 0);
    assert_eq!(app.run(&ro, "cancel.txt"), 1);
    for input in ["bad.txt", "missing.txt", ".", "../outside.txt", "output.txt"] {
        assert_eq!(app.run(&ro, input), 99999, "{input}");
    }
    assert_eq!(fs::read_to_string(data.join("output.txt")).unwrap(), "original content");
    assert_eq!(app.run(&rw, "output.txt"), 3);
    assert_eq!(fs::read_to_string(data.join("output.txt")).unwrap(), "λ🙂");
}
