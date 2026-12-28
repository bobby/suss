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

#[test]
fn winner_reached_through_its_superseded_version_is_kept() {
    // Clojure CLI 1.12.6.1673 resolves both graphs. L1 -> M, overridden to M2,
    // M2 -> L2. With L2 -> M it keeps M2, otherwise M2 is an orphan.
    use crate::{Basis, Layers};
    for cyclic in [true, false] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let (l, m) = (root.join("l"), root.join("m"));
        for dir in [&l, &m, &root.join("a")] {
            fs::create_dir(dir).unwrap();
        }
        exec(&l, &["init", "--quiet"]);
        exec(&m, &["init", "--quiet"]);
        for dir in [&l, &m] {
            commit(dir, "{:paths []}");
        }
        // Nested file repositories are rejected, so seed inferred remotes.
        let cache = Cache {
            directory: root.join("cache"),
            offline: true,
        };
        let remote = |name: &str| format!("https://example.invalid/{name}.git");
        for (dir, name) in [(&l, "l"), (&m, "m")] {
            let base = cache
                .directory
                .join(format!("{:x}", Sha256::digest(remote(name).as_bytes())));
            fs::create_dir_all(&base).unwrap();
            exec(
                &base,
                &[
                    "clone",
                    "--quiet",
                    "--bare",
                    dir.to_str().unwrap(),
                    "repo.git",
                ],
            );
        }
        let cached = |name: &str| {
            cache
                .directory
                .join(format!("{:x}", Sha256::digest(remote(name).as_bytes())))
                .join("repo.git")
        };
        let pin =
            |name: &str, sha: &str| format!(r#"{{:git/url "{}" :git/sha "{sha}"}}"#, remote(name));
        let publish = |dir: &Path, name: &str, contents: &str| {
            let sha = commit(dir, contents);
            exec(
                dir,
                &[
                    "push",
                    "--quiet",
                    "--force",
                    cached(name).to_str().unwrap(),
                    "HEAD:refs/heads/pins",
                ],
            );
            sha
        };
        let m1 = publish(&m, "m", "{}");
        let old = publish(&l, "l", &format!("{{:deps {{x/m {}}}}}", pin("m", &m1)));
        let new = publish(
            &l,
            "l",
            &if cyclic {
                format!(r#"{{:paths ["src2"] :deps {{x/m {}}}}}"#, pin("m", &m1))
            } else {
                r#"{:paths ["src2"]}"#.into()
            },
        );
        let m2 = publish(&m, "m", &format!("{{:deps {{x/l {}}}}}", pin("l", &new)));
        fs::write(
            root.join("a/deps.edn"),
            format!("{{:deps {{x/l {}}}}}", pin("l", &old)),
        )
        .unwrap();
        let project = parse(&format!(
            r#"{{:deps {{d/a {{:local/root "a"}}}} :aliases {{:up {{:override-deps {{x/m {}}}}}}}}}"#,
            pin("m", &m2)
        ))
        .unwrap();
        let basis = Basis::from_layers_with_cache(
            root,
            None,
            Layers {
                project,
                ..Default::default()
            },
            &[Value::keyword("up")],
            Some(&cache),
        )
        .unwrap()
        .0;
        let libs = &basis.graph.libraries;
        assert_eq!(libs["x/l"].revision.as_ref(), Some(&new));
        assert_eq!(libs["x/l"].url, Some(remote("l")));
        assert_eq!(
            libs.get("x/m").and_then(|l| l.revision.as_ref()),
            cyclic.then_some(&m2)
        );
        let reasons = |reason: &str| {
            basis
                .graph
                .trace
                .iter()
                .filter(|d| d.reason == reason && d.library == "x/l")
                .count()
        };
        assert_eq!((reasons("older-version"), reasons("newer-version")), (1, 1));
    }
}

#[test]
fn equivalent_urls_moved_tags_and_explicit_bare_repositories() {
    use crate::{Basis, Layers};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("sub")).unwrap();
    exec(&repo, &["init", "--quiet"]);
    fs::write(repo.join("sub/deps.edn"), "{}").unwrap();
    let first = commit(&repo, "{}");
    exec(&repo, &["tag", "-am", "r", "v1"]);
    let mut cache = Cache {
        directory: root.join("cache"),
        offline: false,
    };
    for (dir, url, sub) in [("a", "file://", "sub"), ("b", "", "sub")] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::write(
            root.join(dir).join("deps.edn"),
            format!(
                r#"{{:deps {{x/l {{:git/url "{url}{}" :git/tag "v1" :git/sha "{}" :deps/root "{sub}"}}}}}}"#,
                repo.display(),
                &first[..8]
            ),
        )
        .unwrap();
    }
    let basis = Basis::from_layers_with_cache(
        root,
        None,
        Layers {
            project: parse(r#"{:deps {d/a {:local/root "a"} d/b {:local/root "b"}}}"#).unwrap(),
            ..Default::default()
        },
        &[],
        Some(&cache),
    )
    .unwrap()
    .0;
    let lib = &basis.graph.libraries["x/l"];
    assert_eq!(lib.url, Some(format!("file://{}", repo.display())));
    assert_eq!(lib.tag.as_deref(), Some("v1"));
    assert_eq!(lib.deps_root.as_deref(), Some(Path::new("sub")));
    assert!(basis.render(None, false).unwrap().contains("file://"));
    // The trace keeps the URL that each request declared.
    let urls = basis.graph.trace.iter().filter(|d| d.library == "x/l");
    assert_eq!(
        urls.map(|d| d.url.clone().unwrap()).collect::<Vec<_>>(),
        [
            format!("file://{}", repo.display()),
            repo.display().to_string()
        ]
    );

    let next = commit(&repo, r#"{:paths ["next"]}"#);
    exec(&repo, &["tag", "--force", "-am", "r", "v1"]);
    let pin = Pin {
        url: format!("file://{}", repo.display()),
        sha: next[..8].into(),
        tag: Some("v1".into()),
    };
    cache.offline = true;
    assert!(cache.acquire(&pin).unwrap_err().contains("offline: cached"));
    cache.offline = false;
    assert_eq!(cache.acquire(&pin).unwrap().revision, next);
    // Hardened Git configurations refuse to discover a bare repository.
    let repository = cache.acquire(&pin).unwrap().repository;
    let hardened = super::bare(&repository)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "safe.bareRepository")
        .env("GIT_CONFIG_VALUE_0", "explicit")
        .args(["rev-parse", "--verify", &next])
        .output()
        .unwrap();
    assert!(hardened.status.success());
}

#[test]
fn kept_winners_match_the_pinned_cli() {
    // Selected Git libraries from Clojure CLI 1.12.6.1673 -Spath. Commits are
    // listed oldest first. A trailing ~ uses a second spelling of the URL and
    // ! excludes a library below that request.
    use crate::{Basis, Layers};
    struct Case {
        commits: &'static [(&'static str, &'static [&'static str])],
        projects: &'static [&'static [&'static str]],
        overrides: &'static [&'static str],
        selected: &'static str,
    }
    let cases = [
        // The path that requests the winner owns its exclusions.
        Case {
            commits: &[
                ("m1", &[]),
                ("n1", &[]),
                ("l1", &["m1"]),
                ("l2", &["n1"]),
                ("m2", &["l2!n"]),
            ],
            projects: &[&["l1"]],
            overrides: &["m2"],
            selected: "l2",
        },
        Case {
            commits: &[
                ("m1", &[]),
                ("n1", &[]),
                ("l1", &["m1"]),
                ("l2", &["n1"]),
                ("m2", &["l2"]),
            ],
            projects: &[&["l1!n"]],
            overrides: &["m2"],
            selected: "l2",
        },
        // An orphan must not upgrade a library requested elsewhere.
        Case {
            commits: &[
                ("m1", &[]),
                ("l1", &["m1"]),
                ("l2", &[]),
                ("n1", &[]),
                ("n2", &[]),
                ("m2", &["l2", "n2"]),
            ],
            projects: &[&["l1"], &["n1"]],
            overrides: &["m2"],
            selected: "l2 n1",
        },
        Case {
            commits: &[
                ("m1", &[]),
                ("l1", &["m1"]),
                ("l2", &[]),
                ("m2", &["l2"]),
                ("q1", &[]),
                ("p1", &["q1"]),
                ("p2", &[]),
                ("q2", &["p2"]),
            ],
            projects: &[&["l1", "p1"]],
            overrides: &["m2", "q2"],
            selected: "l2 p2",
        },
        // Compare revisions fetched through different URL spellings.
        Case {
            commits: &[
                ("l1", &[]),
                ("l2", &[]),
                ("x1", &["l1"]),
                ("x2", &["l1~"]),
                ("w1", &["x2"]),
            ],
            projects: &[&["x1"], &["w1"], &["l2~"]],
            overrides: &[],
            selected: "l2 w1 x2",
        },
        Case {
            commits: &[("l1", &[]), ("l2", &[])],
            projects: &[&["l1"], &["l2~"]],
            overrides: &[],
            selected: "l2",
        },
    ];
    for (index, case) in cases.iter().enumerate() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let mut revisions = std::collections::BTreeMap::new();
        let url = |lib: &str, alternate: bool| {
            format!(
                "https://example.invalid/{lib}{}",
                if alternate { "" } else { ".git" }
            )
        };
        let map = |requests: &[&str], revisions: &std::collections::BTreeMap<&str, String>| {
            let mut entries = String::new();
            for request in requests {
                let (request, excluded) = request.split_once('!').unwrap_or((request, ""));
                let version = request.trim_end_matches('~');
                let lib = &version[..1];
                let excluded = if excluded.is_empty() {
                    String::new()
                } else {
                    format!("x/{excluded}")
                };
                entries.push_str(&format!(
                    r#"x/{lib} {{:git/url "{}" :git/sha "{}" :exclusions [{excluded}]}} "#,
                    url(lib, request.ends_with('~')),
                    revisions[version]
                ));
            }
            entries
        };
        for (version, deps) in case.commits {
            let repo = root.join("repos").join(&version[..1]);
            if !repo.exists() {
                fs::create_dir_all(&repo).unwrap();
                exec(&repo, &["init", "--quiet"]);
            }
            let source = format!(
                r#"{{:paths ["{version}"] :deps {{{}}}}}"#,
                map(deps, &revisions)
            );
            revisions.insert(*version, commit(&repo, &source));
        }
        let cache = Cache {
            directory: root.join("cache"),
            offline: true,
        };
        for repo in fs::read_dir(root.join("repos")).unwrap() {
            let repo = repo.unwrap();
            let lib = repo.file_name().into_string().unwrap();
            for alternate in [false, true] {
                let key = format!("{:x}", Sha256::digest(url(&lib, alternate).as_bytes()));
                let base = cache.directory.join(key);
                fs::create_dir_all(&base).unwrap();
                exec(
                    &base,
                    &[
                        "clone",
                        "--quiet",
                        "--bare",
                        repo.path().to_str().unwrap(),
                        "repo.git",
                    ],
                );
            }
        }
        let mut locals = String::new();
        for (name, requests) in ["a", "b", "y"].iter().zip(case.projects) {
            fs::create_dir(root.join(name)).unwrap();
            let source = format!("{{:deps {{{}}}}}", map(requests, &revisions));
            fs::write(root.join(name).join("deps.edn"), source).unwrap();
            locals.push_str(&format!(r#"d/{name} {{:local/root "{name}"}} "#));
        }
        let project = parse(&format!(
            "{{:deps {{{locals}}} :aliases {{:up {{:override-deps {{{}}}}}}}}}",
            map(case.overrides, &revisions)
        ))
        .unwrap();
        let layers = Layers {
            project,
            ..Default::default()
        };
        let basis = Basis::from_layers_with_cache(
            root,
            None,
            layers,
            &[Value::keyword("up")],
            Some(&cache),
        )
        .unwrap_or_else(|e| panic!("case {index}: {e}"))
        .0;
        let selected = basis
            .graph
            .libraries
            .values()
            .filter_map(|lib| {
                let revision = lib.revision.as_ref()?;
                revisions
                    .iter()
                    .find(|(_, r)| *r == revision)
                    .map(|(v, _)| *v)
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(selected, case.selected, "case {index}");
    }
}
