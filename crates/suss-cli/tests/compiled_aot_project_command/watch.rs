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
        std::thread::spawn(move || errors.lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
        Self(child, rx)
    }
    /// The steps of one rebuild, up to its publication or failure.
    fn rebuild(&self) -> String {
        let mut steps = Vec::new();
        loop {
            let line = self.1.recv_timeout(Duration::from_secs(300)).expect("a rebuild");
            let done = line.starts_with("Published") || line.starts_with("Build failed");
            steps.push(line);
            if done {
                return steps.join("\n");
            }
        }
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
    let plain = "(ns app (:require [host :as h])) (defn run [] (h/next)) (defn twice [] (* 2 (h/next)))";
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
    assert!(steps.contains("Compiled app") && steps.contains("Linked app"), "{steps}");
    assert_eq!(run(), "20");

    // Its own output, another build's source and unrelated files do nothing.
    write("src/other.cljc", "(ns other) (defn run [] 6)");
    write("README.md", "notes");
    watch.idle();

    // A provider edit links again without compiling.
    fs::write(root.join("next.wasm"), provider(30)).unwrap();
    let steps = watch.rebuild();
    assert!(steps.contains("Reused app") && steps.contains("Linked app"), "{steps}");
    assert_eq!(run(), "30");

    // A failed link and a removed provider keep the working output.
    for broken in [Some(b"not wasm".as_slice()), None] {
        match broken {
            Some(bytes) => fs::write(root.join("next.wasm"), bytes).unwrap(),
            None => fs::remove_file(root.join("next.wasm")).unwrap(),
        }
        let steps = watch.rebuild();
        assert!(steps.contains("Build failed") && !steps.contains("Compiled"), "{steps}");
        assert_eq!(run(), "30");
    }
    fs::write(root.join("next.wasm"), provider(40)).unwrap();
    let steps = watch.rebuild();
    assert!(steps.contains("Reused app"), "{steps}");
    assert_eq!(run(), "40");

    // The first reference to a helper fails until its source exists.
    write("src/app.cljc", helped);
    let steps = watch.rebuild();
    assert!(steps.contains("Build failed") && steps.contains("helper"), "{steps}");
    assert_eq!(run(), "40");
    write("src/helper.cljc", "(ns helper) (defn add [x] (+ x 1))");
    let steps = watch.rebuild();
    assert!(steps.contains("Compiled app"), "{steps}");
    assert_eq!(run(), "41");
    write("src/helper.cljc", "(ns helper)\n(defn add [x]\n  (missing x))");
    let steps = watch.rebuild();
    assert!(steps.contains("helper.cljc:2:1: ") && steps.contains("missing"), "{steps}");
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
