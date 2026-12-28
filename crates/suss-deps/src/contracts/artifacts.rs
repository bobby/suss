//! Immutable artifact retrieval. ORAS owns registry auth and transport only.
//! Registry-provided filenames and external URLs are never extraction paths.
use super::*;
use std::{io::Write, process::Command};
fn kw(s: &str) -> Value {
    Value::keyword(s)
}
fn field<'a>(m: &'a Manifest, s: &str) -> Result<Option<&'a str>, String> {
    m.get(&kw(s)).map(|x| string(x, s)).transpose()
}
fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn checked(d: &str) -> Result<&str, String> {
    d.strip_prefix("sha256:")
        .filter(|v| {
            v.len() == 64
                && v.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
        .ok_or_else(|| "expected a lowercase sha256 artifact digest".into())
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn fetch(repo: &str, kind: &str, reference: &str) -> Result<Vec<u8>, String> {
    let mut command = Command::new("oras");
    command.args([kind, "fetch", "--output", "-"]);
    if let Some(port) = repo
        .split('/')
        .next()
        .and_then(|s| s.strip_prefix("127.0.0.1:"))
    {
        if port.parse::<u16>().is_ok()
            && std::env::var_os("SUSS_OCI_LOOPBACK_HTTP").as_deref()
                == Some(std::ffi::OsStr::new("1"))
        {
            command.arg("--plain-http");
        }
    }
    let out = command
        .arg(reference)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("OCI acquisition needs ORAS on PATH: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "OCI {kind} fetch failed for {repo}, check the reference and ORAS credentials"
        ));
    }
    Ok(out.stdout)
}

fn cached(
    cache: &git::Cache,
    repo: &str,
    kind: &str,
    pin: Option<&str>,
    tag: Option<&str>,
    extension: &str,
) -> Result<(PathBuf, String, Vec<u8>), String> {
    let root = cache.directory.join("oci");
    fs::create_dir_all(&root).map_err(io)?;
    let mut bytes = None;
    let expected = if let Some(pin) = pin {
        pin.to_owned()
    } else {
        if cache.offline {
            return Err(format!("offline OCI version needs a lock entry for {repo}"));
        }
        let tag = tag.ok_or("expected :oci/version or :oci/digest")?;
        let data = fetch(repo, kind, &format!("{repo}:{tag}"))?;
        let hash = digest(&data);
        bytes = Some(data);
        hash
    };
    let target = root.join(format!("{}.{extension}", checked(&expected)?));
    let at = |e: std::io::Error| format!("OCI cache {}: {e}", target.display());
    // Entries are published by an atomic rename. Read one without the lock so
    // a read-only cache works offline.
    let lock = if target.is_file() {
        None
    } else {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(target.with_extension(format!("{extension}.lock")))
            .map_err(at)?;
        lock.lock().map_err(at)?;
        Some(lock)
    };
    let data = match target.symlink_metadata() {
        Ok(meta) if meta.is_file() => fs::read(&target).map_err(at)?,
        Ok(_) => return Err("unexpected OCI cache entry type".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if cache.offline {
                return Err(format!("offline OCI cache miss for {repo}@{expected}"));
            }
            let data = match bytes {
                Some(b) => b,
                None => fetch(repo, kind, &format!("{repo}@{expected}"))?,
            };
            if digest(&data) != expected {
                return Err(format!("OCI {kind} digest mismatch for {repo}"));
            }
            let mut tmp = tempfile::NamedTempFile::new_in(&root).map_err(io)?;
            tmp.write_all(&data).map_err(io)?;
            tmp.persist_noclobber(&target).map_err(|e| io(e.error))?;
            data
        }
        Err(e) => return Err(at(e)),
    };
    drop(lock);
    if digest(&data) != expected {
        return Err(format!(
            "corrupt OCI {kind} cache entry {expected}, delete {} to fetch it again",
            target.display()
        ));
    }
    Ok((target, expected, data))
}

fn oci(
    cache: &git::Cache,
    repo: &str,
    coord: &Manifest,
    wit: bool,
    locked: Option<&str>,
) -> Result<(PathBuf, Value), String> {
    let (host, path) = repo
        .split_once('/')
        .ok_or("expected OCI registry/repository")?;
    if !host.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".:-".contains(&c))
        || !path.split('/').all(|s| {
            s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
    {
        return Err("invalid OCI repository, configure credentials through ORAS".into());
    }
    let tag = field(coord, "oci/version")?;
    if tag.is_some_and(|t| {
        t.is_empty()
            || t.len() > 128
            || !t
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }) {
        return Err("invalid OCI version".into());
    }
    let pin = field(coord, "oci/digest")?.or(locked);
    let (_, manifest, bytes) = cached(cache, repo, "manifest", pin, tag, "json")?;
    let doc: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let layers = doc["layers"].as_array().ok_or("missing OCI layers")?;
    let [layer] = layers.as_slice() else {
        return Err("expected one OCI Wasm or WIT layer".into());
    };
    if doc["schemaVersion"] != 2 || layer.get("urls").is_some() {
        return Err("unsupported OCI manifest or external layer".into());
    }
    let extension = match layer["mediaType"].as_str() {
        Some(
            "application/wasm"
            | "application/vnd.wasm.content.layer.v1+wasm"
            | "application/vnd.wasm.content.layer.v1+wasm-component",
        ) => "wasm",
        Some("application/wit" | "text/wit") if wit => "wit",
        _ => return Err("expected OCI Wasm or WIT layer media type".into()),
    };
    let pin = layer["digest"].as_str().ok_or("missing OCI layer digest")?;
    let (path, blob, data) = cached(cache, repo, "blob", Some(pin), None, extension)?;
    if layer["size"].as_u64() != Some(data.len() as u64) {
        return Err("OCI layer size mismatch".into());
    }
    if extension == "wasm" {
        let package = matches!(
            wit_component::decode(&data).map_err(|e| format!("invalid OCI artifact: {e:#}"))?,
            wit_component::DecodedWasm::WitPackage(..)
        );
        if wit != package {
            return Err("OCI layer kind mismatch between WIT and component".into());
        }
    }
    Ok((
        path,
        Value::Map(Manifest::from([
            (kw("oci/digest"), Value::String(manifest)),
            (kw("layer"), Value::String(blob)),
        ])),
    ))
}

impl Basis {
    fn remote(
        &self,
        name: &str,
        coord: &Manifest,
        wit: bool,
        update: bool,
    ) -> Result<Option<(PathBuf, Value)>, String> {
        let repo = field(coord, "oci/repo")?;
        let git = coord.contains_key(&kw("git/sha")) || coord.contains_key(&kw("git/url"));
        if !git && repo.is_none() {
            return Ok(None);
        }
        if (git && repo.is_some()) || coord.contains_key(&kw("local/root")) {
            return Err(format!("{name}: ambiguous artifact coordinates"));
        }
        let cache = self
            .artifact_cache
            .as_ref()
            .ok_or("artifact acquisition needs a configured cache")?;
        let (path, record) = if let Some(repo) = repo {
            let key = artifact_key(name, wit);
            let lock = self.project_root.join("suss.lock.edn");
            let locked = if !update
                && field(coord, "oci/digest")?.is_none()
                && lock.try_exists().map_err(io)?
            {
                let at = |e: String| format!("{}: {e}", lock.display());
                let data = fs::read_to_string(&lock)
                    .map_err(io)
                    .and_then(|text| parse(&text))
                    .map_err(at)?;
                let entry = data
                    .get(&kw("artifacts"))
                    .and_then(|v| map(v, "artifacts").ok())
                    .and_then(|m| m.get(&key))
                    .and_then(|v| map(v, "artifact").ok());
                match entry {
                    Some(m)
                        if m.get(&kw("oci/repo")) == coord.get(&kw("oci/repo"))
                            && m.get(&kw("oci/version")) == coord.get(&kw("oci/version")) =>
                    {
                        Some(
                            field(m, "oci/digest")?
                                .ok_or("missing OCI lock digest")?
                                .to_string(),
                        )
                    }
                    _ => None,
                }
            } else {
                None
            };
            let (path, mut entry) = oci(cache, repo, coord, wit, locked.as_deref())?;
            if let Value::Map(m) = &mut entry {
                for key in ["oci/repo", "oci/version"] {
                    if let Some(v) = coord.get(&kw(key)) {
                        m.insert(kw(key), v.clone());
                    }
                }
            }
            (path, entry)
        } else {
            let sub = field(coord, "deps/root")?.unwrap_or(".");
            if Path::new(sub).components().any(|c| {
                !matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            }) {
                return Err("invalid artifact :deps/root".into());
            }
            let pin = git::Pin::parse(name, coord)?;
            let tree = cache.acquire(&pin)?;
            let path = physical(&tree.root.join(sub))?;
            if !path.starts_with(physical(&tree.root)?) {
                return Err("artifact path escapes Git checkout".into());
            }
            (
                path,
                Value::Map(Manifest::from([
                    (kw("git/sha"), Value::String(tree.revision)),
                    (kw("tree"), Value::String(tree.digest)),
                ])),
            )
        };
        if wit {
            load(path.clone())?;
        } else {
            let bytes = fs::read(&path).map_err(io)?;
            if !matches!(
                wit_component::decode(&bytes)
                    .map_err(|e| format!("{name}: invalid component: {e:#}"))?,
                wit_component::DecodedWasm::Component(..)
            ) {
                return Err(format!("{name}: expected a provider component"));
            }
        }
        Ok(Some((path, record)))
    }

    pub(super) fn artifact_path(
        &self,
        name: &str,
        coord: &Manifest,
        wit: bool,
    ) -> Result<PathBuf, String> {
        match self.remote(name, coord, wit, false)? {
            Some((path, _)) => Ok(path),
            None => local(&self.project_root, coord, name),
        }
    }

    pub(super) fn remote_contract(
        &self,
        name: &str,
        coord: &Manifest,
        library: Option<&Library>,
        update: bool,
    ) -> Result<Option<(PathBuf, Value)>, String> {
        if library.is_some_and(|l| l.revision.is_some())
            && (coord.contains_key(&kw("git/sha")) || coord.contains_key(&kw("git/url")))
        {
            let pin = git::Pin::parse(name, coord)?;
            if pin.url.starts_with("file:") || Path::new(&pin.url).is_absolute() {
                return Err(format!(
                    "{name}: Git dependency cannot request a host file repository"
                ));
            }
        }
        self.remote(name, coord, true, update)
    }

    pub(crate) fn artifact_records(&self, update: bool) -> Result<Manifest, String> {
        let mut records = Manifest::new();
        for (id, (library, v)) in self.wit_coordinates()? {
            let name = symbol(&id, "suss/wit")?;
            if let Some((_, record)) =
                self.remote_contract(&name, map(&v, "suss/wit")?, library, update)?
            {
                records.insert(artifact_key(&name, true), record);
            }
        }
        let key = "suss/components";
        let mut entries = declarations(&self.data, key)?;
        entries.extend(declarations(&self.args, key)?);
        for (id, v) in entries {
            let name = symbol(&id, key)?;
            if let Some((_, record)) = self.remote(&name, map(&v, key)?, false, update)? {
                records.insert(artifact_key(&name, false), record);
            }
        }
        Ok(records)
    }
}
fn artifact_key(name: &str, wit: bool) -> Value {
    Value::String(format!("{}/{name}", if wit { "wit" } else { "component" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Layers;

    #[test]
    fn pinned_layers_are_kind_checked_and_reverified_offline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cache = git::Cache {
            directory: root.join("cache"),
            offline: true,
        };
        let store = cache.directory.join("oci");
        fs::create_dir_all(&store).unwrap();
        let wit = "package demo:api; world provider { export answer: func() -> u32; }";
        let provider = super::super::tests::provider(wit);
        let seed = |data: &[u8], kind: &str, ext: &str| {
            let blob = digest(data);
            let file = store.join(format!("{}.{ext}", checked(&blob).unwrap()));
            fs::write(&file, data).unwrap();
            let manifest=serde_json::to_vec(&serde_json::json!({"schemaVersion":2,"layers":[{"mediaType":kind,"digest":blob,"size":data.len()}]})).unwrap();
            let pin = digest(&manifest);
            fs::write(
                store.join(format!("{}.json", checked(&pin).unwrap())),
                manifest,
            )
            .unwrap();
            (pin, file)
        };
        let (api, wit_file) = seed(wit.as_bytes(), "application/wit", "wit");
        let (runtime, file) = seed(&provider, "application/wasm", "wasm");
        let edn = format!(
            r#"{{:suss/wit {{demo/api {{:oci/repo "example.org/demo/api" :oci/digest "{api}"}}}}
              :suss/components {{demo/p {{:oci/repo "example.org/demo/runtime" :oci/digest "{runtime}" :wit demo/api}}}}}}"#
        );
        let path = root.join("deps.edn");
        let create = |data: &str| {
            fs::write(&path, data).unwrap();
            Basis::from_layers_with_cache(
                root,
                Some(&path),
                Layers {
                    project: parse(data).unwrap(),
                    ..Default::default()
                },
                &[],
                Some(&cache),
            )
            .unwrap()
            .0
        };
        fs::create_dir_all(root.join("lib/src")).unwrap();
        fs::write(root.join("lib/deps.edn"),format!(r#"{{:suss/wit {{demo/api {{:oci/repo "example.org/demo/api" :oci/digest "{api}"}}}}}}"#)).unwrap();
        let nested = create(r#"{:deps {demo/lib {:local/root "lib"}}}"#);
        nested.write_lock(false).unwrap();
        assert!(
            fs::read_to_string(root.join("suss.lock.edn"))
                .unwrap()
                .contains(&api)
        );
        assert_eq!(nested.binding_path("demo/api").unwrap(), wit_file);
        nested.verify_lock().unwrap();
        fs::write(&wit_file, b"tampered").unwrap();
        assert!(nested.verify_lock().unwrap_err().contains("corrupt OCI"));
        fs::write(&wit_file, wit).unwrap();
        fs::remove_file(root.join("suss.lock.edn")).unwrap();
        let basis = create(&edn);
        basis.write_lock(false).unwrap();
        basis.verify_lock().unwrap();
        let mut explicit = parse("{:wit demo/api :exports {}}").unwrap();
        assert!(basis.bind_world(&mut explicit).unwrap().is_some());
        assert!(matches!(explicit.get(&kw("wit")), Some(Value::String(_))));
        assert_eq!(basis.contracts(false).unwrap().components.len(), 1);
        let wrong = create(&edn.replace(&api, &runtime));
        assert!(
            wrong
                .prefetch_artifacts()
                .unwrap_err()
                .contains("kind mismatch")
        );
        let basis = create(&edn);
        fs::write(&file, b"altered").unwrap();
        assert!(basis.verify_lock().unwrap_err().contains("corrupt OCI"));
        fs::remove_file(file).unwrap();
        assert!(
            basis
                .verify_lock()
                .unwrap_err()
                .contains("offline OCI cache miss")
        );
    }
}
