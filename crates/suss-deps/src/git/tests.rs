use super::*;
use crate::parse;
use tempfile::tempdir;

pub(super) fn exec(dir: &Path, args: &[&str]) -> String {
    let git = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Suss Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "tag.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        git.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&git.stderr)
    );
    String::from_utf8(git.stdout).unwrap().trim().into()
}
fn commit(dir: &Path, contents: &str) -> String {
    fs::write(dir.join("deps.edn"), contents).unwrap();
    exec(dir, &["add", "."]);
    exec(dir, &["commit", "-qm", "test"]);
    exec(dir, &["rev-parse", "HEAD"])
}

#[test]
fn coordinates_require_immutable_revisions() {
    let pin = |data: &str| Pin::parse("io.github.example/pkg", &parse(data).unwrap());
    let git = pin(r#"{:tag "stable" :sha "ab12345"}"#).unwrap();
    assert_eq!(git.url, "https://github.com/example/pkg.git");
    for bad in [
        r#"{:git/tag "main"}"#,
        r#"{:git/sha "abcd"}"#,
        r#"{:git/sha "abcdef" :git/tag "../bad"}"#,
        r#"{:sha "abcd" :git/sha "abcd" :tag "v"}"#,
        r#"{:git/url "https://user:secret@example.org/pkg" :sha "abcde" :tag "v"}"#,
        r#"{:git/url "ext::false" :sha "abcde" :tag "v"}"#,
    ] {
        assert!(pin(bad).is_err(), "{bad}")
    }
}

#[test]
fn pinned_git_checkout_is_atomic_verified_and_reusable_offline() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("src");
    fs::create_dir(&dir).unwrap();
    exec(&dir, &["init", "--quiet"]);
    let first = commit(&dir, "{}");
    exec(&dir, &["tag", "-am", "release", "v1"]);
    let second = commit(&dir, r#"{:paths ["src"]}"#);
    let mut cache = Cache {
        directory: tmp.path().join("cache"),
        offline: false,
    };
    let mut pin = Pin {
        url: dir.display().to_string(),
        sha: first[..8].to_owned(),
        tag: Some("v1".into()),
    };
    let checkout = std::thread::scope(|s| {
        let other = s.spawn(|| cache.acquire(&pin).unwrap());
        let checkout = cache.acquire(&pin).unwrap();
        assert_eq!(other.join().unwrap().digest, checkout.digest);
        checkout
    });
    assert_eq!(checkout.revision, first);
    assert_eq!(
        fs::read_to_string(checkout.root.join("deps.edn")).unwrap(),
        "{}"
    );
    pin.sha = second;
    assert!(cache.acquire(&pin).unwrap_err().contains("does not match"));
    pin.tag = None;
    let newer = cache.acquire(&pin).unwrap();
    assert!(newer.descends_from(&checkout).unwrap());
    assert!(!checkout.descends_from(&newer).unwrap());
    assert!(
        cache
            .acquire(&Pin {
                sha: "0".repeat(40),
                ..pin.clone()
            })
            .is_err()
    );
    fs::rename(&dir, tmp.path().join("disconnected")).unwrap();
    cache.offline = true;
    assert_eq!(cache.acquire(&pin).unwrap().root, newer.root);
    fs::write(newer.root.join("extra.cljc"), "bad").unwrap();
    assert!(cache.acquire(&pin).unwrap_err().contains("file set"));
    fs::remove_file(newer.root.join("extra.cljc")).unwrap();
    fs::write(newer.root.join("deps.edn"), "tampered").unwrap();
    assert!(cache.acquire(&pin).unwrap_err().contains("changed"));
}

#[cfg(unix)]
#[test]
fn reject_symlinks_before_publication() {
    let tmp = tempdir().unwrap();
    exec(tmp.path(), &["init", "--quiet"]);
    std::os::unix::fs::symlink("../elsewhere", tmp.path().join("link")).unwrap();
    let sha = commit(tmp.path(), "{}");
    let cache = Cache {
        directory: tmp.path().join("cache"),
        offline: false,
    };
    let pin = Pin {
        url: tmp.path().display().to_string(),
        sha,
        tag: None,
    };
    assert!(cache.acquire(&pin).unwrap_err().contains("symlink"));
}

#[test]
fn mutable_branches_do_not_enter_graph_and_newer_pins_prune_orphans() {
    use crate::{Basis, Layers};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("repo");
    for dir in ["repo/child/src", "left", "right"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    exec(&repo, &["init", "--quiet"]);
    fs::write(repo.join("child/deps.edn"), "{}").unwrap();
    fs::write(repo.join("child/src/lib.cljc"), "(ns lib)").unwrap();
    let first = commit(&repo, r#"{:deps {demo/child {:local/root "child"}}}"#);
    let next = commit(&repo, "{}");
    exec(&repo, &["checkout", "--quiet", "--detach", &first]);
    let divergent = commit(&repo, r#"{:paths ["other"]}"#);
    let cache = Cache {
        directory: root.join("cache"),
        offline: false,
    };
    let coord = |sha: &str| format!(r#"{{:git/url "{}" :git/sha "{sha}"}}"#, repo.display());
    let edge = |dir: &str, sha: &str| {
        fs::write(
            root.join(dir).join("deps.edn"),
            format!("{{:deps {{demo/lib {}}}}}", coord(sha)),
        )
        .unwrap()
    };
    let load = |top: &str| {
        let project=parse(&format!(r#"{{:deps {{demo/left {{:local/root "left"}} demo/right {{:local/root "right"}} {top}}}}}"#)).unwrap();
        Basis::from_layers_with_cache(
            root,
            None,
            Layers {
                project,
                ..Default::default()
            },
            &[],
            Some(&cache),
        )
        .map(|p| p.0)
    };
    edge("left", &first);
    edge("right", &next);
    let basis = load("").unwrap();
    assert_eq!(
        basis.graph.libraries["demo/lib"].revision.as_ref(),
        Some(&next)
    );
    assert!(!basis.graph.libraries.contains_key("demo/child"));
    assert!(
        !basis
            .roots
            .iter()
            .any(|r| r.library.as_deref() == Some("demo/child"))
    );
    edge("right", &divergent);
    edge("left", &next);
    assert!(load("").unwrap_err().contains("divergent"));
    let direct = load(&format!("demo/lib {}", coord(&first))).unwrap();
    assert_eq!(
        direct.graph.libraries["demo/child"].revision.as_ref(),
        Some(&first)
    );
    assert!(
        direct
            .roots
            .iter()
            .any(|r| r.revision.as_ref() == Some(&first))
    );
    let escaping = commit(&repo, r#"{:paths ["../outside"]}"#);
    assert!(
        load(&format!("demo/lib {}", coord(&escaping)))
            .unwrap_err()
            .contains("escapes")
    );
    let escaping = commit(&repo, r#"{:deps {unsafe/lib {:local/root ".."}}}"#);
    assert!(
        load(&format!("demo/lib {}", coord(&escaping)))
            .unwrap_err()
            .contains("escapes")
    );
}

#[test]
fn offline_nested_git_and_alias_override() {
    use crate::{Basis, Layers};
    let tmp = tempdir().unwrap();
    let base = tmp.path();
    let leaf = base.join("leaf");
    let parent = base.join("parent");
    for repo in [&leaf, &parent] {
        fs::create_dir(repo).unwrap();
        exec(repo, &["init", "--quiet"]);
    }
    let first = commit(&leaf, "{}");
    let second = commit(&leaf, r#"{:paths ["alt"]}"#);
    let url = "https://github.com/example/leaf.git";
    let parent_sha = commit(
        &parent,
        &format!(r#"{{:deps {{io.github.example/leaf {{:sha "{first}"}}}}}}"#),
    );
    // Seed two bare repositories without contacting the inferred remote.
    let cache = Cache {
        directory: base.join("cache"),
        offline: true,
    };
    for (src, remote) in [(&leaf, url), (&parent, parent.to_str().unwrap())] {
        let key = format!("{:x}", Sha256::digest(remote.as_bytes()));
        let dir = cache.directory.join(key);
        fs::create_dir_all(&dir).unwrap();
        exec(
            &dir,
            &["clone", "--bare", src.to_str().unwrap(), "repo.git"],
        );
    }
    let project = parse(&format!(
        r#"{{
      :deps {{demo/parent {{:git/url "{}" :git/sha "{parent_sha}"}}}}
      :aliases {{:dev {{:override-deps {{io.github.example/leaf {{:git/sha "{second}"}}}}}}}}
    }}"#,
        parent.display()
    ))
    .unwrap();
    for (aliases, expected) in [(vec![], first), (vec![Value::keyword("dev")], second)] {
        let layers = Layers {
            project: project.clone(),
            ..Default::default()
        };
        let (basis, _) =
            Basis::from_layers_with_cache(base, None, layers, &aliases, Some(&cache)).unwrap();
        assert_eq!(
            basis.graph.libraries["io.github.example/leaf"]
                .revision
                .as_ref(),
            Some(&expected)
        );
    }
}

#[test]
fn only_winning_pin_supplies_child_paths() {
    use crate::{Basis, Layers};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("repo");
    for path in ["a", "b", "repo"] {
        fs::create_dir(root.join(path)).unwrap();
    }
    exec(&repo, &["init", "--quiet"]);
    let old = commit(&repo, r#"{:deps {bad/old {:mvn/version "1"}}}"#);
    let new = commit(&repo, r#"{:deps {bad/new {:local/root "missing"}}}"#);
    let cache = Cache {
        directory: root.join("cache"),
        offline: false,
    };
    let project = parse(r#"{:deps {demo/a {:local/root "a"} demo/b {:local/root "b"}}}"#).unwrap();
    for (a, b) in [(&old, &new), (&new, &old)] {
        for (parent, sha) in [("a", a), ("b", b)] {
            let exclusions = if sha == &new {
                ":exclusions [bad/new]"
            } else {
                ""
            };
            let source = format!(
                r#"{{:deps {{demo/c {{:git/url "{}" :git/sha "{sha}" {exclusions}}}}}}}"#,
                repo.display()
            );
            fs::write(root.join(parent).join("deps.edn"), source).unwrap();
        }
        let layers = Layers {
            project: project.clone(),
            ..Default::default()
        };
        let (basis, _) =
            Basis::from_layers_with_cache(root, None, layers, &[], Some(&cache)).unwrap();
        assert_eq!(basis.graph.libraries.len(), 3);
        assert_eq!(
            basis.graph.libraries["demo/c"].revision.as_ref(),
            Some(&new)
        );
        let losing = basis
            .graph
            .trace
            .iter()
            .find(|edge| edge.reason == "older-version")
            .unwrap();
        assert_eq!(losing.revision.as_ref(), Some(&old));
        let path = basis
            .graph
            .trace
            .iter()
            .find(|edge| edge.library == "bad/new")
            .unwrap();
        assert_eq!(path.reason, "excluded");
        assert_eq!(path.path[0], if a == &new { "demo/a" } else { "demo/b" });
    }
}

#[test]
fn git_artifacts_have_separate_verified_paths_and_need_no_project_code() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("provider");
    fs::create_dir_all(repo.join("wit")).unwrap();
    exec(&repo, &["init", "-q"]);
    fs::write(
        repo.join("wit/pkg.wit"),
        "package demo:math@1.0.0; world api { export answer: func() -> u32; }",
    )
    .unwrap();
    let sha = commit(&repo, "this would not parse as a project");
    let edn = format!(
        r#"{{:suss/wit {{demo/api {{:git/url "file://{}" :git/sha "{sha}" :deps/root "wit"}}}}}}"#,
        repo.display()
    );
    let manifest = root.join("deps.edn");
    fs::write(&manifest, &edn).unwrap();
    let load = |text: &str, offline| {
        crate::Basis::from_layers_with_cache(
            root,
            Some(&manifest),
            crate::Layers {
                project: parse(text).unwrap(),
                ..Default::default()
            },
            &[],
            Some(&Cache {
                directory: root.join("cache"),
                offline,
            }),
        )
        .unwrap()
        .0
    };
    load(&edn, false).write_lock(false).unwrap();
    let basis = load(&edn, true);
    basis.verify_lock().unwrap();
    assert_eq!(
        basis.contracts(true).unwrap().packages["demo/api"].identity,
        "demo:math@1.0.0"
    );
    assert!(
        load(&edn.replace("\"wit\"", "\"../wit\""), true)
            .prefetch_artifacts()
            .is_err()
    );
}
