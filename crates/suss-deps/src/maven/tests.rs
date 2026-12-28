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
        archive(&[("CLOJURE/core.cljc", "reserved")]),
        archive(&[("app.cljc", "1"), ("APP.cljc", "2")]),
    ] {
        fs::write(&jar, bad).unwrap();
        assert!(ctx.local(&jar).is_err());
    }
    assert!(!dir.path().join("escape.cljc").exists());
    fs::write(&jar, archive(&[
            ("META-INF/LICENSE", "text"),
            ("META-INF/license/other", "text"),
            ("demo/app.sus", "(ns demo.app)"),
        ])).unwrap();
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

#[test]
fn local_pom_paths_follow_tools_deps() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = Manifest::new();
    let ctx = Context { cache: None, data: &data };
    let paths = |build: &str| {
        let xml = format!("<project><groupId>demo</groupId><artifactId>app</artifactId><version>1</version>{build}</project>");
        fs::write(root.join("pom.xml"), xml).unwrap();
        let manifest = ctx.pom(root.into())?.pom.unwrap().manifest;
        let Some(Value::Vector(paths)) = parse(&manifest)?.remove(&kw("paths")) else {
            unreachable!()
        };
        Ok::<_, String>(paths.iter().map(|p| edn::print(p).unwrap().replace('"', "")).collect::<Vec<_>>().join(" "))
    };
    fs::create_dir_all(root.join("src/main/clojure")).unwrap();
    // Absent conventional directories are not reported as missing roots.
    assert_eq!(paths("").unwrap(), "src/main/clojure");
    fs::create_dir_all(root.join("src/main/resources")).unwrap();
    let java = "<sourceDirectory>java</sourceDirectory>";
    assert_eq!(
        paths(&format!("<build>{java}</build>")).unwrap(),
        "java src/main/clojure src/main/resources"
    );
    let resources = "<resources><resource><directory>res</directory></resource></resources>";
    assert_eq!(
        paths(&format!("<build>{java}{resources}</build>")).unwrap(),
        "java src/main/clojure res"
    );
    assert!(paths("<build><sourceDirectory>../x</sourceDirectory></build>").is_err());
}

#[test]
fn public_repositories_precede_added_ones() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for id in ["acme", "central", "clojars"] {
        let repo = root.join(id);
        publish(&repo, id, "1", "");
        publish(&repo, "shared", "1", &format!("<description>{id}</description>"));
    }
    let url = |id: &str| format!(r#""{id}" {{:url "file://{}"}} "#, root.join(id).display());
    let data = parse(&format!("{{:mvn/repos {{{}{}{}}}}}", url("acme"), url("clojars"), url("central"))).unwrap();
    let cache = git::Cache { directory: root.join("cache"), offline: false };
    let ctx = Context { cache: Some(&cache), data: &data };
    let pom = ctx.download("org.demo/shared", "1", "pom").unwrap();
    assert!(String::from_utf8(pom).unwrap().contains("central"));
    assert!(ctx.download("org.demo/acme", "1", "pom").is_ok());
}

#[test]
fn graphs_match_the_pinned_cli() {
    // Libraries selected by Clojure CLI 1.12.6.1673 with -A:up -Spath from an
    // equivalent local repository.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repo = root.join("releases");
    let deps = |items: &[String]| format!("<dependencies>{}</dependencies>", items.concat());
    let v = |version: &str| format!("<version>{version}</version>");
    for version in ["1.0", "1.2", "1.10"] {
        publish(&repo, "leaf", version, "");
    }
    publish(&repo, "other", "1.0", "");
    publish(&repo, "test-only", "1.0", "");
    publish(
        &repo,
        "parent",
        "1.0",
        &format!(
            "<packaging>pom</packaging><properties><other.version>1.0</other.version></properties><dependencyManagement>{}</dependencyManagement>",
            deps(&[dependency("leaf", &v("1.2"))])
        ),
    );
    publish(
        &repo,
        "managed",
        "1.0",
        &format!(
            "<parent><groupId>org.demo</groupId><artifactId>parent</artifactId><version>1.0</version></parent>{}",
            deps(&[
                dependency("leaf", ""),
                dependency("other", &v("${other.version}"))
            ])
        ),
    );
    publish(&repo, "low", "1.0", &deps(&[dependency("leaf", &v("1.0"))]));
    publish(&repo, "high", "1.0", &deps(&[dependency("leaf", &v("1.10"))]));
    publish(
        &repo,
        "scoped",
        "1.0",
        &deps(&[
            dependency("test-only", "<version>1.0</version><scope>test</scope>"),
            dependency("other", "<version>1.0</version><scope>runtime</scope>"),
            dependency("leaf", "<version>1.0</version><optional>true</optional>"),
        ]),
    );
    publish(
        &repo,
        "excluding",
        "1.0",
        &deps(&[dependency(
            "low",
            "<version>1.0</version><exclusions><exclusion><groupId>org.demo</groupId><artifactId>leaf</artifactId></exclusion></exclusions>",
        )]),
    );
    publish(
        &repo,
        "providing",
        "1.0",
        &deps(&[
            dependency("leaf", "<version>1.2</version><scope>provided</scope>"),
            dependency("other", &v("1.0")),
        ]),
    );
    // The overridden middle version is the only path to the newer alt.
    publish(&repo, "alt", "1.0", &deps(&[dependency("mid", &v("1.0"))]));
    publish(&repo, "alt", "2.0", "");
    publish(&repo, "mid", "1.0", "");
    publish(&repo, "mid", "2.0", &deps(&[dependency("alt", &v("2.0"))]));
    publish(&repo, "top", "1.0", &deps(&[dependency("alt", &v("1.0"))]));
    // A child replaces what it inherits before any property expands.
    publish(
        &repo,
        "base",
        "1.0",
        &format!(
            "<packaging>pom</packaging><properties><leaf.version>1.0</leaf.version></properties><dependencyManagement>{}</dependencyManagement>{}",
            deps(&[
                dependency("leaf", &v("${leaf.version}")),
                dependency("other", &v("${project.version}")),
                dependency("test-only", "<version>1.0</version><scope>test</scope>"),
                dependency("low", "<version>1.0</version><exclusions><exclusion><groupId>org.demo</groupId><artifactId>leaf</artifactId></exclusion></exclusions>"),
            ]),
            deps(&[dependency("leaf", ""), dependency("mid", &v("1.0"))])
        ),
    );
    publish(&repo, "other", "2.0", "");
    let parent = "<parent><groupId>org.demo</groupId><artifactId>base</artifactId><version>1.0</version></parent>";
    for (name, model) in [
        ("property", "<properties><leaf.version><!-- newer -->1.2</leaf.version></properties>".into()),
        ("remanaged", format!("<dependencyManagement>{}</dependencyManagement>", deps(&[dependency("leaf", &v("1.10"))]))),
        ("rescoped", deps(&[
            dependency("leaf", "<scope>test</scope>"),
            dependency("mid", "<version>1.0</version><optional>true</optional>"),
        ])),
        ("versioned", deps(&[dependency("other", ""), dependency("test-only", ""), dependency("low", "")])),
    ] {
        publish(&repo, name, "2.0", &format!("{parent}{model}"));
    }
    publish(&repo, "short", "1", "");
    publish(&repo, "short", "1.0", "");
    publish(&repo, "asks-short", "1.0", &deps(&[dependency("short", &v("1"))]));
    publish(&repo, "asks-long", "1.0", &deps(&[dependency("short", &v("1.0"))]));
    let cache = git::Cache {
        directory: root.join("cache"),
        offline: false,
    };
    let map = |requests: &str| {
        requests
            .split_whitespace()
            .map(|request| {
                let (request, excluded) = request.split_once('!').unwrap_or((request, ""));
                let (name, version) = request.split_once('@').unwrap();
                let excluded = if excluded.is_empty() {
                    String::new()
                } else {
                    format!("org.demo/{excluded}")
                };
                format!(
                    r#"org.demo/{name} {{:mvn/version "{version}" :exclusions [{excluded}]}} "#
                )
            })
            .collect::<String>()
    };
    for (requests, overrides, expected) in [
        ("low@1.0 high@1.0", "", "high@1.0 leaf@1.10 low@1.0"),
        ("managed@1.0", "", "leaf@1.2 managed@1.0 other@1.0"),
        ("scoped@1.0", "", "other@1.0 scoped@1.0"),
        ("excluding@1.0", "", "excluding@1.0 low@1.0"),
        ("providing@1.0", "", "other@1.0 providing@1.0"),
        ("low@1.0!leaf", "", "low@1.0"),
        ("low@1.0!leaf high@1.0", "", "high@1.0 leaf@1.10 low@1.0"),
        ("high@1.0 leaf@1.0", "", "high@1.0 leaf@1.0"),
        ("high@1.0", "leaf@1.2", "high@1.0 leaf@1.2"),
        ("top@1.0", "mid@2.0", "alt@2.0 top@1.0"),
        ("property@2.0", "", "leaf@1.2 mid@1.0 property@2.0"),
        ("remanaged@2.0", "", "leaf@1.10 mid@1.0 remanaged@2.0"),
        ("rescoped@2.0", "", "rescoped@2.0"),
        ("versioned@2.0", "", "leaf@1.0 low@1.0 mid@1.0 other@2.0 versioned@2.0"),
        ("asks-short@1.0 asks-long@1.0", "", "asks-long@1.0 asks-short@1.0 short@1.0"),
    ] {
        let project = parse(&format!(
            r#"{{:mvn/repos {{"demo" {{:url "file://{}"}}}} :deps {{{}}}
                :aliases {{:up {{:override-deps {{{}}}}}}}}}"#,
            repo.display(),
            map(requests),
            map(overrides)
        ))
        .unwrap();
        // Only the demo repository, so the test never uses the network.
        let mut project = project;
        let Some(Value::Map(repos)) = project.get_mut(&kw("mvn/repos")) else {
            unreachable!()
        };
        for id in ["central", "clojars"] {
            let demo = repos[&Value::String("demo".into())].clone();
            repos.insert(Value::String(id.into()), demo);
        }
        let layers = Layers {
            project,
            ..Default::default()
        };
        let basis = Basis::from_layers_with_cache(root, None, layers, &[kw("up")], Some(&cache))
            .unwrap_or_else(|e| panic!("{requests}: {e}"))
            .0;
        let selected = basis
            .graph
            .libraries
            .iter()
            .map(|(lib, entry)| {
                let name = lib.strip_prefix("org.demo/").unwrap();
                format!("{name}@{}", entry.revision.as_ref().unwrap())
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(selected, expected, "{requests}");
    }
}

#[test]
fn pom_libraries_can_be_checked_and_locked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("lib/src/main/clojure")).unwrap();
    fs::write(root.join("lib/src/main/clojure/q.cljc"), "(ns q)").unwrap();
    let pom = "<project><groupId>x</groupId><artifactId>lib</artifactId><version>1</version></project>";
    fs::write(root.join("lib/pom.xml"), pom).unwrap();
    let app = r#"{:paths [] :deps {x/lib {:local/root "lib" :deps/manifest :pom}}}"#;
    fs::write(root.join("deps.edn"), app).unwrap();
    let basis = || Basis::load(&root.join("deps.edn")).unwrap();
    basis().contracts(true).unwrap();
    basis().check_dependencies().unwrap();
    basis().write_lock(false).unwrap();
    basis().verify_lock().unwrap();
    // A conventional directory that appears later changes the selected paths.
    fs::create_dir_all(root.join("lib/src/main/resources")).unwrap();
    fs::write(root.join("lib/src/main/resources/r.cljc"), "(ns r)").unwrap();
    assert!(basis().verify_lock().unwrap_err().contains("stale"));
}
