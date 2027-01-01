//! Projects that share a deps.edn with the JVM (#933).
use super::Command;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

pub(super) fn publish(repository: &Path, name: &str, model: &str, files: &[(&str, &str)]) {
    let mut jar = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (path, text) in files {
        jar.start_file(*path, zip::write::SimpleFileOptions::default()).unwrap();
        jar.write_all(text.as_bytes()).unwrap();
    }
    let jar = jar.finish().unwrap().into_inner();
    let pom = format!("<project><groupId>org.demo</groupId><artifactId>{name}</artifactId><version>1</version>{model}</project>");
    let directory = repository.join("org/demo").join(name).join("1");
    fs::create_dir_all(&directory).unwrap();
    for (suffix, data) in [("jar", jar), ("pom", pom.into_bytes())] {
        let file = directory.join(format!("{name}-1.{suffix}"));
        fs::write(format!("{}.sha256", file.display()), format!("{:x}", Sha256::digest(&data))).unwrap();
        fs::write(file, data).unwrap();
    }
}

#[test]
fn jvm_only_dependencies_resolve_and_explain_themselves() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let repository = root.join("repository");
    publish(&repository, "json", "", &[("demo/json_reader.clj", "(ns demo.json-reader)"), ("LICENSE", "text"), ("license/a", "text")]);
    // Suss supports neither profiles nor version ranges, and skips only those.
    let profile = "<profiles><profile><dependencies/></profile></profiles>";
    let dependency = |name: &str, version: &str| format!(
        "<dependency><groupId>org.demo</groupId><artifactId>{name}</artifactId><version>{version}</version></dependency>");
    publish(&repository, "beneath", "", &[("beneath.cljc", "(ns beneath)")]);
    publish(&repository, "java", &format!("{profile}<dependencies>{}{}</dependencies>",
        dependency("ranged", "[1,2)"), dependency("beneath", "1")), &[("demo/Main.class", "bytecode")]);
    let dependencies = ["json", "java"].map(|name| dependency(name, "1")).concat();
    publish(&repository, "portable", &format!("<dependencies>{dependencies}</dependencies>"),
        &[("demo/portable.cljc", "(ns demo.portable #?(:clj (:require [demo.json-reader]))) (def value 42)")]);
    let project = |libraries: &str| fs::write(root.join("deps.edn"), format!(
        "{{:paths [\"src\"] :mvn/repos {{\"central\" {{:url \"file://{}\"}}}} :deps {{{libraries}}}}}", repository.display())).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("src/app/main.cljc"),
        "(ns app.main (:require [demo.portable :as portable] #?(:clj [demo.json-reader])))\n(defn -main [& _] (println portable/value))\n").unwrap();
    fs::write(root.join("src/app/wrong.cljc"), "(ns app.wrong (:require [demo.json-reader]))\n(defn -main [& _] nil)\n").unwrap();
    let suss = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_suss")).current_dir(root)
        .env("SUSS_GIT_DIR", root.join("cache")).arg("-Srepro").args(args).output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();

    // Direct.
    project("org.demo/json {:mvn/version \"1\"} org.demo/portable {:mvn/version \"1\"}");
    let output = suss(&["-M", "-m", "app.main"]);
    assert_eq!(text(&output.stdout), "42\n", "{output:?}");

    // Transitive, then from the lock and cache alone.
    publish(&repository, "profiled", profile, &[("profiled.cljc", "(ns profiled)")]);
    project("org.demo/profiled {:mvn/version \"1\"}");
    let output = suss(&["deps", "list"]);
    assert!(text(&output.stderr).contains("unsupported Maven dependency profiles"), "{output:?}");
    project("org.demo/portable {:mvn/version \"1\"}");
    let output = suss(&["deps", "lock"]);
    assert!(output.status.success(), "{output:?}");
    fs::remove_dir_all(&repository).unwrap();
    let output = suss(&["--locked", "--offline", "-M", "-m", "app.main"]);
    assert_eq!(text(&output.stdout), "42\n", "{output:?}");

    let output = suss(&["--locked", "--offline", "-M", "-m", "app.wrong"]);
    assert!(!output.status.success());
    let error = text(&output.stderr);
    assert!(error.contains("No source for namespace demo.json-reader that Suss can compile. org.demo/json has only demo/json_reader.clj, which is JVM source."), "{error}");

    let output = suss(&["--locked", "--offline", "deps", "list"]);
    assert_eq!(text(&output.stdout), "org.demo/beneath 1\norg.demo/java 1 (no portable source)\norg.demo/json 1 (no portable source)\norg.demo/portable 1\n", "{output:?}");
    let output = suss(&["--locked", "--offline", "deps", "check"]);
    let checked = text(&output.stdout);
    assert!(checked.contains("org.demo/java has no portable source. Suss code cannot require it.\n  skipped unsupported Maven dependency profiles of java\n  skipped org.demo/ranged: unsupported Maven coordinate org.demo/ranged [1,2), use a pinned release\n"), "{checked}");
    assert!(checked.contains("org.demo/json has no portable source") && !checked.contains("org.demo/portable has"), "{output:?}");
}
