//! Application WIT keeps normal wit-parser lookup. Only a missing package
//! with an exact release identity can be supplied by the compiler.
use super::{AotOptions, AsyncImportMapping, CompileError, CompileResult, Path};
use crate::portable::wasi::Release;
use std::{borrow::Cow, collections::BTreeSet, fs};
use wit_parser::{
    PackageId, Resolve, ResolveError, ResolveErrorKind, UnresolvedPackageGroup, WorldId, WorldItem,
};

pub(super) fn application(path: &Path) -> CompileResult<(Resolve, PackageId)> {
    crate::build_cache::inputs::tree(path);
    let mut resolve = Resolve::new();
    match resolve.push_path(path) {
        Ok((package, _)) => Ok((resolve, package)),
        Err(error) => {
            if let Some(ResolveErrorKind::PackageNotFound { requested, .. }) =
                error.downcast_ref::<ResolveError>().map(ResolveError::kind)
            {
                let release = Release::load().map_err(|e| CompileError::Wit(e.message))?;
                if release.contains(requested) {
                    return with_release(path, &release);
                }
            }
            let message = format!("Failed to resolve WIT {}: {error:#}", path.display());
            Err(if error.downcast_ref::<std::io::Error>().is_some() {
                CompileError::Io(message)
            } else {
                CompileError::Wit(message)
            })
        }
    }
}

fn io(error: std::io::Error) -> CompileError {
    CompileError::Io(error.to_string())
}

fn group(path: &Path) -> CompileResult<UnresolvedPackageGroup> {
    if path.is_dir() {
        return UnresolvedPackageGroup::parse_dir(path)
            .map_err(|e| CompileError::Wit(format!("{}: {e:#}", path.display())));
    }
    let source = fs::read_to_string(path).map_err(io)?;
    UnresolvedPackageGroup::parse(path, &source)
        .map_err(|(map, e)| CompileError::Wit(e.render(&map)))
}

// Merge before linking: pushing a package into a Resolve that already
// contains that identity is a wit-parser invariant violation. A project may
// provide any subset of the transitive graph, including nested packages.
fn with_release(path: &Path, release: &Release) -> CompileResult<(Resolve, PackageId)> {
    let mut resolve = Resolve::new();
    let main = group(path)?;
    let mut deps = Vec::new();
    let directory = path.join("deps");
    if path.is_dir() && directory.try_exists().map_err(io)? {
        let mut entries = fs::read_dir(&directory)
            .map_err(io)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(io)?;
        entries.sort();
        for entry in entries {
            let extension = entry.extension().and_then(|s| s.to_str());
            if entry.is_dir() || extension == Some("wit") {
                deps.push(group(&entry)?);
            } else if matches!(extension, Some("wasm" | "wat")) {
                resolve
                    .push_file(&entry)
                    .map_err(|e| CompileError::Wit(format!("{}: {e:#}", entry.display())))?;
            }
        }
    }
    let mut present = BTreeSet::new();
    let mut needed = BTreeSet::new();
    for group in std::iter::once(&main).chain(&deps) {
        for package in std::iter::once(&group.main).chain(&group.nested) {
            if resolve.package_names.contains_key(&package.name) {
                return Err(CompileError::Wit(format!(
                    "Duplicate WIT package {}",
                    package.name
                )));
            }
            present.insert(package.name.clone());
            needed.extend(package.foreign_deps.keys().cloned());
        }
    }
    while let Some(name) = needed.pop_first() {
        if resolve.package_names.contains_key(&name)
            || !present.insert(name.clone())
            || !release.contains(&name)
        {
            continue;
        }
        let dep = release
            .primary(&name)
            .map_err(|e| CompileError::Wit(e.message))?;
        needed.extend(dep.main.foreign_deps.keys().cloned());
        deps.push(dep);
    }
    let package = resolve
        .push_groups(main, deps)
        .map_err(|e| CompileError::Wit(format!("Failed to resolve WIT {}: {e}", path.display())))?;
    Ok((resolve, package))
}

// CLI and project mappings use a single path-to-var table for WASI. Let WIT
// determine which functions suspend. Preserve duplicates for authority checks.
pub(super) fn bindings<'a>(
    resolve: &Resolve,
    world: WorldId,
    options: &'a AotOptions,
) -> CompileResult<Cow<'a, AotOptions>> {
    if options.imports.is_empty() {
        return Ok(Cow::Borrowed(options));
    }
    let release = Release::load().map_err(|e| CompileError::Wit(e.message))?;
    let mut pending = BTreeSet::new();
    for (key, item) in &resolve.worlds[world].imports {
        let WorldItem::Interface { id, .. } = item else {
            continue;
        };
        let interface = &resolve.interfaces[*id];
        let Some(package) = interface.package else {
            continue;
        };
        if release.contains(&resolve.packages[package].name) {
            let prefix = resolve.name_world_key(key);
            for (name, function) in &interface.functions {
                if function.kind.is_async() {
                    pending.insert(format!("{prefix}#{name}"));
                }
            }
        }
    }
    if pending.is_empty() {
        return Ok(Cow::Borrowed(options));
    }
    let mut mapped = options.clone();
    mapped.imports.retain(|(path, source)| {
        if !pending.contains(path) {
            return true;
        }
        mapped.async_imports.push(AsyncImportMapping {
            wit_name: path.clone(),
            source: source.clone(),
        });
        false
    });
    Ok(Cow::Owned(mapped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_resolves_all_primary_packages_and_keeps_explicit_dependencies() {
        let root = tempfile::tempdir().unwrap();
        let wit = root.path().join("app.wit");
        fs::write(
            &wit,
            "package example:host;
            world api {
                import wasi:cli/environment@0.3.1;
                import wasi:http/types@0.3.1;
            }",
        )
        .unwrap();
        let packages = |path: &Path| {
            let (resolve, _) = application(path).unwrap();
            resolve
                .packages
                .iter()
                .map(|(_, package)| package.name.to_string())
                .collect::<BTreeSet<_>>()
        };
        let expected = [
            "example:host",
            "wasi:cli@0.3.1",
            "wasi:clocks@0.3.1",
            "wasi:filesystem@0.3.1",
            "wasi:http@0.3.1",
            "wasi:random@0.3.1",
            "wasi:sockets@0.3.1",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(packages(&wit), expected);

        // A user-supplied transitive dependency has precedence even if another
        // embedded package also uses that identity.
        let deps = root.path().join("deps");
        fs::create_dir(&deps).unwrap();
        fs::write(
            deps.join("clocks.wit"),
            include_str!("../../../../../../vendor/wasi/wasi-wit-0.3.1/clocks/clocks.wit"),
        )
        .unwrap();
        assert_eq!(packages(root.path()), expected);
        fs::write(
            deps.join("clocks.wit"),
            "package wasi:clocks@0.3.1; interface other {}",
        )
        .unwrap();
        let error = application(root.path())
            .err()
            .expect("must retain explicit clocks");
        assert!(matches!(error, CompileError::Wit(_)), "{error}");
    }
}
