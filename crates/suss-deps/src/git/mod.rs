//! Source acquisition through system Git. No checkout hooks, smudge filters,
//! build steps or submodule recursion during project discovery.
use super::{Manifest, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

#[cfg(test)]
mod tests;
mod tree;

#[derive(Clone, Debug)]
pub struct Cache {
    pub directory: PathBuf,
    pub offline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pin {
    pub url: String,
    pub sha: String,
    pub tag: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Checkout {
    pub(crate) remote: String,
    pub(crate) tag: Option<String>,
    pub root: PathBuf,
    pub revision: String,
    pub repository: PathBuf,
    pub digest: String,
}

fn field<'a>(coord: &'a Manifest, name: &str) -> Result<Option<&'a str>, String> {
    match coord.get(&Value::keyword(name)) {
        Some(Value::String(v)) if !v.is_empty() && !v.contains(char::is_control) => Ok(Some(v)),
        None => Ok(None),
        _ => Err(format!(
            ":{name} must be a nonempty string without control characters"
        )),
    }
}

fn infer(lib: &str) -> Option<String> {
    let (group, repo) = lib.split_once('/')?;
    let (service, owner) = group.rsplit_once('.')?;
    for part in [repo, owner] {
        if part.is_empty()
            || part == "."
            || part == ".."
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return None;
        }
    }
    let host = match service {
        "io.github" | "com.github" => "github.com",
        "io.gitlab" | "com.gitlab" => "gitlab.com",
        "org.codeberg" | "page.codeberg" => "codeberg.org",
        "org.bitbucket" | "io.bitbucket" => "bitbucket.org",
        "com.beanstalkapp" | "io.beanstalkapp" => {
            return Some(format!("https://{owner}.git.beanstalkapp.com/{repo}.git"));
        }
        "ht.sr" => return Some(format!("https://git.sr.ht/~{owner}/{repo}")),
        _ => return None,
    };
    Some(format!("https://{host}/{owner}/{repo}.git"))
}

impl Pin {
    pub fn parse(lib: &str, coord: &Manifest) -> Result<Self, String> {
        let get = |key: &str| {
            let full = format!("git/{key}");
            match (field(coord, &full)?, field(coord, key)?) {
                (Some(_), Some(_)) => Err(format!("use only one of :{full} and :{key}")),
                (a, b) => Ok(a.or(b)),
            }
        };
        let tag = get("tag")?.map(str::to_owned);
        let sha = get("sha")?
            .ok_or("a pinned :git/sha is required")?
            .to_ascii_lowercase();
        if !(4..=40).contains(&sha.len())
            || !sha.bytes().all(|c| c.is_ascii_hexdigit())
            || (tag.is_none() && sha.len() != 40)
        {
            return Err("expected a full 40-digit :git/sha or a SHA prefix with :git/tag".into());
        }
        if let Some(tag) = &tag {
            if !git()
                .args(["check-ref-format", &format!("refs/tags/{tag}")])
                .output()
                .map_err(git_error)?
                .status
                .success()
            {
                return Err("invalid :git/tag".into());
            }
        }
        let url = field(coord, "git/url")?
            .map(str::to_owned)
            .or_else(|| infer(lib))
            .ok_or("cannot infer :git/url from library name")?;
        let valid = if let Some(remote) = url.strip_prefix("https://") {
            !remote.split('/').next().unwrap_or("").contains('@') && !remote.contains(['?', '#'])
        } else {
            url.starts_with("ssh://")
                || url.starts_with("git@")
                || url.starts_with("file:///")
                || Path::new(&url).is_absolute()
        };
        if !valid
            || url.contains("::")
            || (url.starts_with("ssh://")
                && url[6..].split('/').next().unwrap_or("").contains(':')
                && url[6..].split('@').next().unwrap_or("").contains(':')
                && url.contains('@'))
        {
            return Err(
                "use a credential-free HTTPS URL, SSH or an absolute local Git path".into(),
            );
        }
        Ok(Self { url, sha, tag })
    }
}

fn git() -> Command {
    let mut cmd = Command::new("git");
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "fetch.recurseSubmodules=false",
            "-c",
            "gc.auto=0",
        ]);
    cmd
}

fn git_error(error: std::io::Error) -> String {
    format!("could not run system Git: {error}")
}
fn io_error(error: std::io::Error) -> String {
    format!("Git cache: {error}")
}

// Name the bare repository explicitly. safe.bareRepository=explicit disables
// discovery from the current directory.
fn bare(repository: &Path) -> Command {
    let mut cmd = git();
    cmd.arg("--git-dir").arg(repository);
    cmd
}

fn run(repository: &Path, args: &[&str]) -> Result<Output, String> {
    bare(repository).args(args).output().map_err(git_error)
}

fn revision(dir: &Path, reference: &str) -> Result<Option<String>, String> {
    let result = run(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ],
    )?;
    Ok(result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned()))
}

impl Cache {
    pub fn acquire(&self, pin: &Pin) -> Result<Checkout, String> {
        let key = format!("{:x}", Sha256::digest(pin.url.as_bytes()));
        let dir = self.directory.join(key);
        fs::create_dir_all(&dir).map_err(io_error)?;
        let dir = dir.canonicalize().map_err(io_error)?;
        let lock = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("lock"))
            .map_err(io_error)?;
        lock.lock().map_err(io_error)?;
        let repository = dir.join("repo.git");
        if !repository.join("HEAD").is_file() {
            if self.offline {
                return Err("offline: Git repository missing from cache".into());
            }
            if !git()
                .current_dir(&dir)
                .args(["init", "--quiet", "--bare", "--template=", "repo.git"])
                .output()
                .map_err(git_error)?
                .status
                .success()
            {
                return Err("cannot initialize bare Git cache".into());
            }
        }
        let reference = pin
            .tag
            .as_ref()
            .map(|t| format!("refs/tags/{t}"))
            .unwrap_or_else(|| pin.sha.clone());
        let mut found = revision(&repository, &reference)?;
        // Refresh a cached tag once when the coordinate no longer matches it.
        let moved = found.as_ref().is_some_and(|r| !r.starts_with(&pin.sha));
        if found.is_none() || (moved && !self.offline) {
            if self.offline {
                return Err("offline: requested Git revision is not cached".into());
            }
            let spec = if pin.tag.is_some() {
                format!("+{reference}:{reference}")
            } else {
                reference.clone()
            };
            // Never surface Git's remote diagnostics. They may include credential helper output.
            let result = bare(&repository)
                .env("GIT_ALLOW_PROTOCOL", protocols(&pin.url))
                .args([
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-tags",
                    "--quiet",
                    "--",
                    &pin.url,
                    &spec,
                ])
                .output()
                .map_err(git_error)?;
            if !result.status.success() {
                return Err(format!(
                    "Git fetch failed for {reference}, check the revision and repository access"
                ));
            }
            found = revision(&repository, &reference)?;
        }
        let revision = found.ok_or("Git reference does not identify a commit")?;
        if !revision.starts_with(&pin.sha) {
            return Err(format!(
                "{}:git/tag resolves to {revision}, which does not match :git/sha {}",
                if self.offline { "offline: cached " } else { "" },
                pin.sha
            ));
        }
        let root = dir.join(&revision);
        let digest = tree::materialize(&repository, &revision, &root)?;
        Ok(Checkout {
            remote: pin.url.clone(),
            tag: pin.tag.clone(),
            root,
            revision,
            repository,
            digest,
        })
    }
}

impl Checkout {
    pub fn descends_from(&self, other: &Self) -> Result<bool, String> {
        // Two URL spellings use separate caches. A fetched commit brings its
        // ancestors, so either cache may hold both commits.
        for repository in [&self.repository, &other.repository] {
            let status = run(
                repository,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &other.revision,
                    &self.revision,
                ],
            )?
            .status;
            match status.code() {
                Some(0) => return Ok(true),
                Some(1) => return Ok(false),
                _ => (),
            }
        }
        Err(format!(
            "cannot compare Git revisions {} from {} and {} from {}, pin the library directly",
            self.revision, self.remote, other.revision, other.remote
        ))
    }
}

fn protocols(url: &str) -> &'static str {
    if url.starts_with("file:///") || Path::new(url).is_absolute() {
        "file"
    } else {
        "https:ssh"
    }
}

impl super::Library {
    /// A different default branch tip may not descend from the selected commit.
    pub fn remote_head(&self) -> Result<Option<String>, String> {
        let Some(url) = &self.url else {
            return Ok(None);
        };
        let output = git()
            .env("GIT_ALLOW_PROTOCOL", protocols(url))
            .args(["ls-remote", "--exit-code", "--", url, "HEAD"])
            .output()
            .map_err(git_error)?;
        if output.status.success() {
            if let Some(sha) = String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .next()
            {
                if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Ok(Some(sha.into()));
                }
            }
        }
        Err("cannot resolve remote Git HEAD".into())
    }
}
