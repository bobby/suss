use super::*;
use std::io::Cursor;
use zip::write::SimpleFileOptions;

fn archive(files: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    z.add_directory("META-INF/maven/", SimpleFileOptions::default()).unwrap();
    for (name, text) in files {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(text.as_bytes()).unwrap()
    }
    let mut bytes = z.finish().unwrap().into_inner();
    let header = bytes.windows(4).position(|b| b == b"PK\x01\x02").unwrap();
    // Synthetic directory entry like math.combinatorics 0.3.0.
    bytes[header+5] = 3;
    bytes[header+40..header+42].fill(0xff);
    bytes
}
fn publish(root: &Path, name: &str, version: &str, model: &str) {
    let dir = root.join("org/demo").join(name).join(version);
    fs::create_dir_all(&dir).unwrap();
    let xml = format!(
        "<project><groupId>org.demo</groupId><artifactId>{name}</artifactId><version>{version}</version>{model}</project>"
    );
    let jar = archive(&[
        (
            &format!("{name}.cljc"),
            &format!("(ns {name}) (def value {version})"),
        ),
        ("entry.txt", "resource"),
        ("Bytecode.class", "excluded"),
    ]);
    for (suffix, data) in [("jar", jar), ("pom", xml.into_bytes())] {
        let file = format!("{name}-{version}.{suffix}");
        fs::write(dir.join(&file), &data).unwrap();
        fs::write(dir.join(format!("{file}.sha256")), sha(&data)).unwrap();
    }
}
fn dependency(name: &str, extra: &str) -> String {
    format!(
        "<dependency><groupId>org.demo</groupId><artifactId>{name}</artifactId>{extra}</dependency>"
    )
}
#[test]
fn local_repository_graph_and_verified_offline_replay() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repo = root.join("releases");
    let common = dependency("common", "<version>1</version>");
    let model = format!(
        "<properties><ver>2</ver></properties><dependencyManagement><dependencies>{}</dependencies></dependencyManagement><dependencies>{}{}{}</dependencies>",
        dependency("common", "<version>${ver}</version>"),
        dependency("common", "<scope>runtime</scope>"),
        dependency("unused", "<scope>test</scope>"),
        dependency("unused", "<optional>true</optional>")
    );
    publish(
        &repo,
        "first",
        "1",
        &format!("<dependencies>{common}</dependencies>"),
    );
    publish(&repo, "second", "1", &model);
    publish(&repo, "common", "1", "");
    publish(&repo, "common", "2", "");
    let config = format!(
        r#"{{:mvn/repos {{"central" {{:url "file://{}"}}}} :deps {{org.demo/first {{:mvn/version "1"}} org.demo/second {{:mvn/version "1"}} org.clojure/clojure {{:mvn/version "1.12.6"}}}}}}"#,
        repo.display()
    );
    let path = root.join("deps.edn");
    fs::write(&path, &config).unwrap();
    let load = |offline| {
        Basis::from_layers_with_cache(
            root,
            Some(&path),
            Layers {
                project: parse(&config).unwrap(),
                ..Default::default()
            },
            &[],
            Some(&git::Cache {
                directory: root.join("cache"),
                offline,
            }),
        )
        .map(|p| p.0)
    };
    let basis = load(false).unwrap();
    assert_eq!(basis.graph.libraries.len(), 3);
    assert!(
        basis
            .graph
            .trace
            .iter()
            .any(|d| d.reason == "platform-provided")
    );
    let selected = &basis.graph.libraries["org.demo/common"];
    assert_eq!(selected.revision.as_deref(), Some("2"));
    let src = &selected.paths[0];
    assert_eq!(
        fs::read_to_string(src.join("common.cljc")).unwrap(),
        "(ns common) (def value 2)"
    );
    assert!(src.join("entry.txt").exists());
    assert!(!src.join("Bytecode.class").exists());
    basis.write_lock(false).unwrap();
    fs::remove_dir_all(&repo).unwrap();
    load(true).unwrap().verify_lock().unwrap();
    fs::write(src.join("entry.txt"), "changed").unwrap();
    assert!(load(true).unwrap_err().contains("corrupt JAR"));
}
#[test]
fn local_archives_and_poms_are_data_only() {
    let dir = tempfile::tempdir().unwrap();
    let cache = git::Cache {
        directory: dir.path().join("cache"),
        offline: true,
    };
    let data = Manifest::new();
    let ctx = Context {
        cache: Some(&cache),
        data: &data,
    };
    let jar = dir.path().join("app.jar");
    for bad in [
        b"not a jar".to_vec(),
        archive(&[("app.class", "bytecode")]),
        archive(&[("../escape.cljc", "traversal")]),
    ] {
        fs::write(&jar, bad).unwrap();
        assert!(ctx.local(&jar).is_err());
    }
    assert!(!dir.path().join("escape.cljc").exists());
    fs::write(&jar, archive(&[("demo/app.sus", "(ns demo.app)")])).unwrap();
    assert!(
        ctx.local(&jar)
            .unwrap()
            .root
            .join("src/demo/app.sus")
            .exists()
    );
    fs::write(dir.path().join("pom.xml"),"<project><groupId>demo</groupId><artifactId>app</artifactId><version>1</version><build><sourceDirectory>app</sourceDirectory></build></project>").unwrap();
    assert!(
        ctx.pom(dir.path().into())
            .unwrap()
            .pom
            .unwrap()
            .manifest
            .contains("\"app\"")
    );
}

#[test]
fn local_pom_observations_contain_the_exact_input() {
    let dir = tempfile::tempdir().unwrap();
    // Observed paths are canonical. macOS temporary directories are symlinks.
    let root = &dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("lib/app")).unwrap();
    let path = root.join("lib/pom.xml");
    let xml = "<project><groupId>demo</groupId><artifactId>lib</artifactId><version>1</version><build><sourceDirectory>app</sourceDirectory></build></project>\n";
    fs::write(&path, xml).unwrap();
    let basis = Basis::from_layers_with_cache(
        root,
        None,
        Layers {
            project: parse(r#"{:deps {demo/lib {:local/root "lib" :deps/manifest :pom}}}"#).unwrap(),
            ..Default::default()
        },
        &[],
        None,
    ).unwrap().0;
    assert_eq!(basis.graph.inputs[&path], xml);
}
