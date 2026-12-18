//! Embedded upstream WASI sources. See vendor/wasi/LICENSE.md and the release
//! lock for provenance. Packaging alone grants no imports to a component.
use super::Diagnostic;
use sha2::{Digest, Sha256};
use wit_parser::{Resolve, UnresolvedPackageGroup};

const LOCK: &str = include_str!("../../../../docs/roadmap/wasi-wit-lock.json");

macro_rules! sources {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("../../../../vendor/wasi/wasi-wit-0.3.1/", $path)))),+]
    };
}

// The official command distribution has its own dependency copies. Some
// packages publish only a subset of their primary interfaces in deps/.
const COMMAND: &[(&str, &str)] = sources![
    "cli/cli.wit",
    "cli/deps/clocks.wit",
    "cli/deps/filesystem.wit",
    "cli/deps/random.wit",
    "cli/deps/sockets.wit",
];
const PRIMARY: &[(&str, &str)] = sources![
    "cli/cli.wit",
    "clocks/clocks.wit",
    "random/random.wit",
    "filesystem/filesystem.wit",
    "sockets/sockets.wit",
    "http/http.wit",
];

fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..0,
        message: message.into(),
    }
}

pub(super) struct Release(serde_json::Value);

impl Release {
    pub fn load() -> Result<Self, Diagnostic> {
        let lock: serde_json::Value = serde_json::from_str(LOCK)
            .map_err(|e| error(format!("Invalid embedded WASI lock: {e}")))?;
        if lock["release"] != "v0.3.1" {
            return Err(error("Embedded WASI profile requires WASI v0.3.1"));
        }
        Ok(Self(lock))
    }

    fn parse(&self, (path, source): (&str, &str)) -> Result<UnresolvedPackageGroup, Diagnostic> {
        let entry = &self.0["files"][path];
        let digest = format!("{:x}", Sha256::digest(source.as_bytes()));
        if entry["sha256"] != digest {
            return Err(error(format!(
                "Embedded WASI source identity mismatch: {path}"
            )));
        }
        let group = UnresolvedPackageGroup::parse(path, source).map_err(|(map, e)| {
            error(format!("Invalid embedded WIT {path}: {}", e.render(&map)))
        })?;
        if entry["package"] != group.main.name.to_string() {
            return Err(error(format!(
                "Embedded WASI package identity mismatch: {path}"
            )));
        }
        Ok(group)
    }

    pub fn command(&self, resolve: &mut Resolve) -> Result<wit_parser::PackageId, Diagnostic> {
        let main = self.parse(COMMAND[0])?;
        let deps = COMMAND[1..]
            .iter()
            .map(|p| self.parse(*p))
            .collect::<Result<_, _>>()?;
        resolve
            .push_groups(main, deps)
            .map_err(|e| error(format!("Failed to resolve command dependency graph: {e}")))
    }

    pub fn contains(&self, package: &wit_parser::PackageName) -> bool {
        self.0["packages"].get(package.to_string()).is_some()
    }

    pub fn primary(
        &self,
        package: &wit_parser::PackageName,
    ) -> Result<UnresolvedPackageGroup, Diagnostic> {
        let name = package.to_string();
        let source = PRIMARY
            .iter()
            .find(|(path, _)| self.0["files"][*path]["package"] == name)
            .ok_or_else(|| error(format!("Missing embedded WASI package {package}")))?;
        self.parse(*source)
    }
}

/// Resolve the primary package graph with its exact release identities. The
/// command compiler separately uses the official command distribution.
pub fn official_graph(timezone: bool) -> Result<Resolve, Diagnostic> {
    let release = Release::load()?;
    let mut resolve = Resolve::new();
    if timezone {
        resolve.features.insert("clocks-timezone".to_owned());
    }
    let main = release.parse(PRIMARY[0])?;
    let deps = PRIMARY[1..]
        .iter()
        .map(|p| release.parse(*p))
        .collect::<Result<_, _>>()?;
    resolve
        .push_groups(main, deps)
        .map_err(|e| error(format!("Failed to resolve WASI graph: {e}")))?;
    Ok(resolve)
}
