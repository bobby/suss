//! Which edits recompile, relink or leave a watched build alone.
use super::{Command, success};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Watch(Child, mpsc::Receiver<String>);
impl Watch {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .args(["-Srepro", "watch", "--build", "app"])
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let errors = BufReader::new(child.stderr.take().unwrap());
        std::thread::spawn(move || {
            errors
                .lines()
                .map_while(Result::ok)
                .try_for_each(|l| tx.send(l))
        });
        Self(child, rx)
    }
    /// The steps of one rebuild, up to its publication or failure.
    fn rebuild(&self) -> String {
        let mut steps = Vec::new();
        loop {
            let line = self
                .1
                .recv_timeout(Duration::from_secs(300))
                .expect("a rebuild");
            let done = line.starts_with("Published") || line.starts_with("Build failed");
            steps.push(line);
            if done {
                return steps.join("\n");
            }
        }
    }
    /// A repaired dependency links the unchanged application again, without
    /// publishing the same output.
    fn reused(&self) {
        let line = self
            .1
            .recv_timeout(Duration::from_secs(300))
            .expect("a rebuild");
        assert!(line.contains("Reused app"), "{line}");
    }
    /// Several polls pass without another build.
    fn idle(&self) {
        if let Ok(line) = self.1.recv_timeout(Duration::from_secs(3)) {
            panic!("unexpected rebuild: {line}");
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn provider(n: u32) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(component
  (core module $m (func (export "f") (result i32) i32.const {n}))
  (core instance $i (instantiate $m))
  (func (export "next") (result u32) (canon lift (core func $i "f"))))"#
    ))
    .unwrap()
}

#[test]
fn watch_rebuilds_only_affected_steps_and_keeps_the_last_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    write(
        "app.wit",
        "package demo:app; world app { import next: func() -> u32; export run: func() -> u32; }",
    );
    write(
        "other.wit",
        "package demo:other; world other { export run: func() -> u32; }",
    );
    let manifest = |entry: &str| {
        format!(
            r#"{{:suss/components {{demo/next {{:local/root "next.wasm"}}}}
 :suss/builds {{:app {{:wit "app.wit" :namespace app :bindings host :output "out/app.wasm"
                     :exports {{"run" app/{entry}}} :providers {{"next" {{:component demo/next}}}}}}
               :other {{:wit "other.wit" :namespace other :output "out/other.wasm"
                       :exports {{"run" other/run}}}}}}}}"#
        )
    };
    let plain =
        "(ns app (:require [host :as h])) (defn run [] (h/next)) (defn twice [] (* 2 (h/next)))";
    let helped = "(ns app (:require [host :as h] [helper])) (defn run [] (helper/add (h/next))) (defn twice [] (* 2 (h/next)))";
    write("deps.edn", &manifest("run"));
    write("src/app.cljc", plain);
    write("src/other.cljc", "(ns other) (defn run [] 5)");
    fs::write(root.join("next.wasm"), provider(20)).unwrap();
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root)
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap();
        success(&output);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let run = || cli(&["run", "out/app.wasm", "--invoke", "run"]);
    cli(&["compile", "--build", "other"]);
    let other = fs::read(root.join("out/other.wasm")).unwrap();

    let watch = Watch::start(root);
    let steps = watch.rebuild();
    assert!(
        steps.contains("Compiled app") && steps.contains("Linked app"),
        "{steps}"
    );
    assert_eq!(run(), "20");

    // Its own output, another build's source and unrelated files do nothing.
    write("src/other.cljc", "(ns other) (defn run [] 6)");
    write("README.md", "notes");
    watch.idle();

    // A provider edit links again without compiling.
    fs::write(root.join("next.wasm"), provider(30)).unwrap();
    let steps = watch.rebuild();
    assert!(
        steps.contains("Reused app") && steps.contains("Linked app"),
        "{steps}"
    );
    assert_eq!(run(), "30");

    // A failed link and a removed provider keep the working output.
    for broken in [Some(b"not wasm".as_slice()), None] {
        match broken {
            Some(bytes) => fs::write(root.join("next.wasm"), bytes).unwrap(),
            None => fs::remove_file(root.join("next.wasm")).unwrap(),
        }
        let steps = watch.rebuild();
        assert!(
            steps.contains("Build failed") && !steps.contains("Compiled"),
            "{steps}"
        );
        assert_eq!(run(), "30");
    }
    fs::write(root.join("next.wasm"), provider(40)).unwrap();
    let steps = watch.rebuild();
    assert!(steps.contains("Reused app"), "{steps}");
    assert_eq!(run(), "40");

    // The first reference to a helper fails until its source exists.
    write("src/app.cljc", helped);
    let steps = watch.rebuild();
    assert!(
        steps.contains("Build failed") && steps.contains("helper"),
        "{steps}"
    );
    assert_eq!(run(), "40");
    write("src/helper.cljc", "(ns helper) (defn add [x] (+ x 1))");
    let steps = watch.rebuild();
    assert!(steps.contains("Compiled app"), "{steps}");
    assert_eq!(run(), "41");
    write(
        "src/helper.cljc",
        "(ns helper)\n(defn add [x]\n  (missing x))",
    );
    let steps = watch.rebuild();
    assert!(
        steps.contains("helper.cljc:3:4: ") && steps.contains("missing"),
        "{steps}"
    );
    assert_eq!(run(), "41");

    // Without the last reference the helper no longer affects the build.
    write("src/app.cljc", plain);
    let steps = watch.rebuild();
    assert!(steps.contains("Compiled app"), "{steps}");
    assert_eq!(run(), "40");
    fs::remove_file(root.join("src/helper.cljc")).unwrap();
    watch.idle();

    // Another entry function selects a different set of live definitions.
    write("deps.edn", &manifest("twice"));
    let steps = watch.rebuild();
    assert!(steps.contains("Compiled app"), "{steps}");
    assert_eq!(run(), "80");
    write("deps.edn", &manifest("absent"));
    assert!(watch.rebuild().contains("Build failed"));
    assert_eq!(run(), "80");
    assert_eq!(fs::read(root.join("out/other.wasm")).unwrap(), other);
}

#[test]
fn watch_recovers_when_a_local_library_is_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
    for path in ["src", "outer", "inner/src"] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    write(
        "app.wit",
        "package demo:app; world app { export run: func() -> u32; }",
    );
    write(
        "deps.edn",
        r#"{:deps {demo/outer {:local/root "outer"}}
 :suss/builds {:app {:wit "app.wit" :namespace app :output "app.wasm" :exports {"run" app/run}}}}"#,
    );
    write(
        "src/app.cljc",
        "(ns app (:require [inner])) (defn run [] inner/value)",
    );
    let outer = r#"{:deps {demo/inner {:local/root "../inner"}}}"#;
    write("outer/deps.edn", outer);
    write("inner/deps.edn", "{}");
    write("inner/src/inner.cljc", "(ns inner) (def value 7)");

    let watch = Watch::start(root);
    assert!(watch.rebuild().contains("Published"));
    // A dependency of a dependency is unreadable, then missing.
    write("inner/deps.edn", "{:paths [");
    assert!(watch.rebuild().contains("Build failed"));
    write("inner/deps.edn", "{}");
    watch.reused();
    fs::rename(root.join("inner"), root.join("away")).unwrap();
    assert!(watch.rebuild().contains("Build failed"));
    fs::rename(root.join("away"), root.join("inner")).unwrap();
    watch.reused();
    write("outer/deps.edn", "[]");
    assert!(watch.rebuild().contains("Build failed"));
    write("outer/deps.edn", outer);
    watch.reused();
    write("inner/src/inner.cljc", "(ns inner) (def value 8)");
    assert!(watch.rebuild().contains("Compiled app"));
}

#[cfg(unix)]
#[test]
fn watch_follows_a_retargeted_library_link() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
    for (name, value) in [("v1", 1), ("v2", 2)] {
        fs::create_dir_all(root.join(name).join("src")).unwrap();
        write(&format!("{name}/deps.edn"), "{}");
        write(
            &format!("{name}/src/lib.cljc"),
            &format!("(ns lib) (def v {value})"),
        );
    }
    fs::create_dir(root.join("src")).unwrap();
    write(
        "src/app.cljc",
        "(ns app (:require [lib])) (defn run [] lib/v)",
    );
    write(
        "app.wit",
        "package demo:app; world app { export run: func() -> u32; }",
    );
    write(
        "deps.edn",
        r#"{:deps {demo/lib {:local/root "current"}}
 :suss/builds {:app {:wit "app.wit" :namespace app :output "app.wasm" :exports {"run" app/run}}}}"#,
    );
    symlink("v1", root.join("current")).unwrap();
    let watch = Watch::start(root);
    assert!(watch.rebuild().contains("Published"));
    // Replace the link in one step, so that no poll finds it missing.
    symlink("v2", root.join("next")).unwrap();
    fs::rename(root.join("next"), root.join("current")).unwrap();
    assert!(watch.rebuild().contains("Compiled app"));
}

#[test]
fn watch_recovers_with_cyclic_local_libraries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
    for path in ["src", "a", "b", "c", "other"] {
        fs::create_dir(root.join(path)).unwrap();
    }
    write(
        "app.wit",
        "package demo:app; world app { export run: func() -> u32; }",
    );
    write("src/app.cljc", "(ns app) (defn run [] 7)");
    write(
        "deps.edn",
        r#"{:deps {demo/a {:local/root "a"} demo/other {:local/root "other"}}
 :suss/builds {:app {:wit "app.wit" :namespace app :output "app.wasm" :exports {"run" app/run}}}}"#,
    );
    // Each library reaches the others by ever longer relative paths.
    for (name, x, y) in [("a", "b", "c"), ("b", "a", "c"), ("c", "a", "b")] {
        write(
            &format!("{name}/deps.edn"),
            &format!(
                r#"{{:deps {{demo/{x} {{:local/root "../{x}"}} demo/{y} {{:local/root "../{y}"}}}}}}"#
            ),
        );
    }
    write("other/deps.edn", "{}");
    let watch = Watch::start(root);
    assert!(watch.rebuild().contains("Published"));
    write("other/deps.edn", "[]");
    assert!(watch.rebuild().contains("Build failed"));
    write("other/deps.edn", "{}");
    watch.reused();
}

#[cfg(unix)]
#[test]
fn watch_and_its_repl_survive_an_interrupt() {
    use std::{io::Write, os::unix::process::CommandExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("app.wit"),
        "package demo:app; world app { export run: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"{:suss/builds {:app {:wit "app.wit" :namespace app :output "app.wasm" :exports {"run" app/run}}}}"#,
    )
    .unwrap();
    let source = |n: u32| {
        fs::write(
            root.join("src/app.cljc"),
            format!("(ns app) (defn run [] {n})"),
        )
        .unwrap()
    };
    source(1);
    let mut child = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(root)
        .args(["-Srepro", "watch", "--build", "app", "--repl"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // As in a terminal, an interrupt reaches the watcher and its REPL.
        .process_group(0)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let errors = tx.clone();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let stderr = BufReader::new(child.stderr.take().unwrap());
    std::thread::spawn(move || {
        stdout
            .lines()
            .map_while(Result::ok)
            .try_for_each(|l| tx.send(l))
    });
    std::thread::spawn(move || {
        stderr
            .lines()
            .map_while(Result::ok)
            .try_for_each(|l| errors.send(l))
    });
    let wait = |text: &str| loop {
        let line = rx.recv_timeout(Duration::from_secs(300)).expect(text);
        if line.contains(text) {
            break;
        }
    };
    writeln!(input, "[:sum (+ 1 2)]").unwrap();
    wait("[:sum 3]");
    writeln!(input, "(do (println :spinning) (loop [] (recur)))").unwrap();
    wait(":spinning");
    unsafe { nix::libc::kill(-(child.id() as i32), nix::libc::SIGINT) };
    wait("Interrupted");
    writeln!(input, "[:sum (+ 2 2)]").unwrap();
    wait("[:sum 4]");
    source(2);
    wait("Published");
    drop(input);
    assert!(child.wait().unwrap().success());
}
