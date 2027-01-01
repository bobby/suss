//! Source-only Maven acquisition. JAR classes and repository build extensions never execute.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    process::Command,
};
mod pom;
fn kw(s: &str) -> Value {
    Value::keyword(s)
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn safe(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !s.contains("..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub(crate) struct Context<'a> {
    pub data: &'a Manifest,
    pub cache: Option<&'a git::Cache>,
}
#[derive(Clone, Debug)]
pub(crate) struct Source {
    pub root: PathBuf,
    pub version: Option<String>,
    pub digest: Option<String>,
    pub pom: Option<LocalPom>,
}

#[derive(Clone, Debug)]
pub(crate) struct LocalPom {
    pub xml: String,
    pub manifest: String,
}

fn request(repo: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
    if let Some(base) = repo.strip_prefix("file://") {
        let base = physical(Path::new(base))?;
        let path = base.join(name);
        if !path.try_exists().map_err(err)? {
            return Ok(None);
        }
        if !physical(&path)?.starts_with(&base) {
            return Err("Maven file escapes repository".into());
        }
        return fs::read(path).map(Some).map_err(err);
    }
    if !repo.starts_with("https://")
        || repo.contains(['@', '?', '#'])
        || repo.contains(char::is_whitespace)
    {
        return Err("expected HTTPS Maven repository, configure credentials using netrc".into());
    }
    let mut curl = Command::new("curl");
    curl.args([
        "--disable",
        "--silent",
        "--proto",
        "=https",
        "--max-time",
        "60",
        "--max-filesize",
        "134217728",
        "--write-out",
        "%{http_code}",
    ]);
    if let Some(file) = std::env::var_os("SUSS_MVN_NETRC") {
        curl.arg("--netrc-file").arg(file);
    }
    let result = curl
        .arg(format!("{}/{name}", repo.trim_end_matches('/')))
        .output()
        .map_err(|e| format!("Maven downloads require curl: {e}"))?;
    let mut data = result.stdout;
    if !result.status.success() || data.len() < 3 {
        return Err(format!("Maven transport failed for {name}"));
    }
    match &data[data.len() - 3..] {
        b"200" => {
            data.truncate(data.len() - 3);
            Ok(Some(data))
        }
        b"404" => Ok(None),
        code => Err(format!(
            "Maven HTTP {} for {name}",
            String::from_utf8_lossy(code)
        )),
    }
}

impl Context<'_> {
    fn repositories(&self) -> Result<Vec<String>, String> {
        let mut repos = BTreeMap::from([
            (
                "central".to_string(),
                "https://repo.maven.apache.org/maven2".to_string(),
            ),
            ("clojars".into(), "https://repo.clojars.org".into()),
        ]);
        if let Some(value) = self.data.get(&kw("mvn/repos")) {
            let Value::Map(entries) = value else {
                return Err("expected :mvn/repos map".into());
            };
            for (key, v) in entries {
                let (Value::String(name), Value::Map(options)) = (key, v) else {
                    return Err("expected string repository id and map".into());
                };
                let Some(Value::String(url)) = options.get(&kw("url")) else {
                    return Err("missing Maven repository :url".into());
                };
                if options.len() != 1 {
                    return Err("only :url supported for :mvn/repos".into());
                }
                repos.insert(name.clone(), url.clone());
            }
        }
        // Ask the public repositories first, as tools.deps does, so an added
        // repository cannot replace the artifacts they publish.
        let public = ["central", "clojars"].map(|id| repos.remove(id));
        Ok(public.into_iter().flatten().chain(repos.into_values()).collect())
    }

    fn download(&self, id: &str, version: &str, ext: &str) -> Result<Vec<u8>, String> {
        let (group, artifact) = id.split_once('/').ok_or("expected Maven group/artifact")?;
        pinned(group, artifact, version)?;
        let cache = self.cache.ok_or("Maven resolution needs a cache")?;
        let key = format!(
            "{}/{artifact}/{version}/{artifact}-{version}.{ext}",
            group.replace('.', "/")
        );
        let repos = self.repositories()?;
        let root = cache
            .directory
            .join("maven")
            .join(sha(repos.join("\n").as_bytes()));
        fs::create_dir_all(&root).map_err(err)?;
        let path = root.join(sha(key.as_bytes()));
        let guard = lock(&path)?;
        if path.try_exists().map_err(err)? {
            let data = fs::read(path.join("data")).map_err(err)?;
            if sha(&data) != fs::read_to_string(path.join("sha256")).map_err(err)? {
                return Err(format!("corrupt cached Maven artifact {key}"));
            }
            return Ok(data);
        }
        if cache.offline {
            return Err(format!("offline Maven cache miss for {key}"));
        }
        for repo in repos {
            let Some(bytes) = request(&repo, &key)? else {
                continue;
            };
            let hash = sha(&bytes);
            let (sum, actual) = if let Some(sum) = request(&repo, &format!("{key}.sha256"))? {
                (sum, hash.clone())
            } else {
                (
                    request(&repo, &format!("{key}.sha1"))?
                        .ok_or_else(|| format!("missing checksum for {key}"))?,
                    format!("{:x}", sha1::Sha1::digest(&bytes)),
                )
            };
            if !String::from_utf8_lossy(&sum)
                .split_whitespace()
                .next()
                .is_some_and(|v| v.eq_ignore_ascii_case(&actual))
            {
                return Err(format!("Maven checksum mismatch for {key}"));
            }
            let tmp = tempfile::tempdir_in(&root).map_err(err)?;
            fs::write(tmp.path().join("data"), &bytes).map_err(err)?;
            fs::write(tmp.path().join("sha256"), hash).map_err(err)?;
            fs::rename(tmp.path(), &path).map_err(err)?;
            drop(guard);
            return Ok(bytes);
        }
        Err(format!("unavailable Maven artifact {key}"))
    }

    pub fn acquire(&self, id: &str, version: &str) -> Result<Source, String> {
        let pom = self.download(id, version, "pom")?;
        let data = self.download(id, version, "jar")?;
        let model = self.model(std::str::from_utf8(&pom).map_err(err)?, &data)?;
        if model.identity != format!("{id}@{version}") {
            return Err(format!("POM identity mismatch for {id}"));
        }
        let manifest = model.manifest(None)?;
        let mut source = self.extract(data, manifest)?;
        source.version = Some(version.into());
        Ok(source)
    }
    /// Suss compiles nothing from a JVM-only library. When its POM needs a
    /// Maven feature that Suss does not have, skip only what needs it.
    fn model(&self, pom: &str, jar: &[u8]) -> Result<pom::Model, String> {
        pom::Model::read(self, pom, !portable(&open(jar)?), 0)
    }
    pub fn local(&self, path: &Path) -> Result<Source, String> {
        let bytes = fs::read(path).map_err(err)?;
        let pom = path.with_extension("pom");
        let manifest = if pom.try_exists().map_err(err)? {
            self.model(&fs::read_to_string(pom).map_err(err)?, &bytes)?.manifest(None)?
        } else {
            LEAF.into()
        };
        self.extract(bytes, manifest)
    }
    pub fn pom(&self, root: PathBuf) -> Result<Source, String> {
        let input = fs::read_to_string(root.join("pom.xml")).map_err(err)?;
        let model = pom::Model::read(self, &input, false, 0)?;
        let manifest = model.manifest(Some(&root))?;
        Ok(Source {
            root,
            pom: Some(LocalPom {
                xml: input,
                manifest,
            }),
            digest: None,
            version: None,
        })
    }
    fn extract(&self, data: Vec<u8>, manifest: String) -> Result<Source, String> {
        let cache = self.cache.ok_or("JAR resolution needs a cache")?;
        let dir = cache.directory.join("jars");
        fs::create_dir_all(&dir).map_err(err)?;
        let digest = sha(&data);
        let root = dir.join(format!("{}-{}", digest, sha(manifest.as_bytes())));
        let _guard = lock(&root)?;
        let tmp = tempfile::tempdir_in(&dir).map_err(err)?;
        let src = tmp.path().join("src");
        fs::create_dir(&src).map_err(err)?;
        fs::write(tmp.path().join("deps.edn"), manifest).map_err(err)?;
        let mut archive = open(&data)?;
        let mut remaining = 128 * 1024 * 1024u64;
        // A JVM-only library keeps just its Clojure sources, so that requiring
        // one can say why Suss has nothing to compile. One with ClojureScript
        // source keeps everything, as in the caches of earlier versions.
        let whole = portable(&archive) || archive.file_names().flatten().any(|name| name.ends_with(".cljs"));
        // File systems may ignore case, so compare names without it.
        let (mut files, mut folders) = (BTreeSet::new(), BTreeSet::new());
        archive.validate_header_consistency().map_err(err)?;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(err)?;
            let name = file.name().map_err(err)?;
            if !whole && (!name.ends_with(".clj") || name == "clojure/core.clj") {
                continue;
            }
            if !name.is_ascii()
                || name.contains(['\\', ':', '\0'])
                || name
                    .trim_end_matches('/')
                    .split('/')
                    .any(|p| matches!(p, "" | "." | ".."))
                || file.enclosed_name().is_none()
            {
                return Err(format!("unsafe JAR entry {name:?}"));
            }
            // Some Maven archivers use 0xffff Unix mode for synthetic
            // directory records. Never materialize a directory record or
            // inherit its mode. Only validated regular entries create parents.
            if name.ends_with('/') && file.size() == 0 {
                continue;
            }
            if file.is_symlink() || file.is_dir() {
                return Err(format!("unsafe JAR entry {name:?}"));
            }
            if name.ends_with(".class") {
                continue;
            }
            let folded = name.to_ascii_lowercase();
            if matches!(
                Path::new(&folded).with_extension("").to_str(),
                Some("clojure/core" | "cljs/core" | "suss/core")
            ) {
                return Err("JAR attempts to supply a reserved bootstrap namespace".into());
            }
            let parents: Vec<_> = folded.match_indices('/').map(|(i, _)| &folded[..i]).collect();
            if files.contains(&folded)
                || folders.contains(&folded)
                || parents.iter().any(|dir| files.contains(*dir))
            {
                // Merged archives often hold both META-INF/LICENSE and
                // META-INF/license/. Neither affects compilation.
                if folded.starts_with("meta-inf/") {
                    continue;
                }
                return Err(format!("JAR entry {name:?} collides with an earlier entry"));
            }
            folders.extend(parents.into_iter().map(String::from));
            files.insert(folded);
            if files.len() > 50000 {
                return Err("too many JAR entries".into());
            }
            let dest = src.join(name.as_ref());
            remaining = remaining
                .checked_sub(file.size())
                .ok_or("JAR expansion limit exceeded")?;
            fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
            let mut output =
                fs::File::create_new(&dest).map_err(|e| format!("JAR entry {name:?}: {e}"))?;
            let expected = file.size();
            let count =
                std::io::copy(&mut file.by_ref().take(expected + 1), &mut output).map_err(err)?;
            if count != expected {
                return Err("JAR entry size mismatch".into());
            }
            output.flush().map_err(err)?;
        }
        if root.try_exists().map_err(err)? {
            verify(tmp.path(), &root)?;
        } else {
            fs::rename(tmp.path(), &root).map_err(err)?
        }
        Ok(Source {
            root: physical(&root)?,
            version: None,
            digest: Some(digest),
            pom: None,
        })
    }
}

fn pinned(group: &str, artifact: &str, version: &str) -> Result<(), String> {
    if ![group, artifact, version].into_iter().all(safe)
        || version.ends_with("-SNAPSHOT")
        || matches!(version, "RELEASE" | "LATEST")
    {
        return Err(format!("unsupported Maven coordinate {group}/{artifact} {version}, use a pinned release"));
    }
    Ok(())
}
/// The manifest of a library with no dependencies.
const LEAF: &str = "{:paths [\"src\"]}";

type Archive<'a> = zip::ZipArchive<std::io::Cursor<&'a [u8]>>;

fn open(data: &[u8]) -> Result<Archive<'_>, String> {
    zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(err)
}
/// Whether the JAR has source that Suss can compile.
fn portable(archive: &Archive<'_>) -> bool {
    archive.file_names().flatten().any(|name| {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        // This file only names the readers of tags.
        matches!(extension, Some("cljc" | "sus")) && name != "data_readers.cljc"
    })
}
fn lock(path: &Path) -> Result<fs::File, String> {
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(err)?;
    lock.lock().map_err(err)?;
    Ok(lock)
}
fn verify(expected: &Path, actual: &Path) -> Result<(), String> {
    let meta = actual.symlink_metadata().map_err(err)?;
    if meta.is_dir() && expected.is_dir() {
        if actual.read_dir().map_err(err)?.count() != expected.read_dir().map_err(err)?.count() {
            return Err("corrupt JAR cache".into());
        }
        for child in expected.read_dir().map_err(err)? {
            let child = child.map_err(err)?;
            verify(&child.path(), &actual.join(child.file_name()))?;
        }
    } else if !meta.is_file()
        || !expected.is_file()
        || fs::read(expected).map_err(err)? != fs::read(actual).map_err(err)?
    {
        return Err(format!("corrupt JAR cache at {}", actual.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
