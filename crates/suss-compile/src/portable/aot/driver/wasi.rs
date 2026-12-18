//! Application WIT keeps normal wit-parser lookup. Only a missing package
//! with an exact release identity can be supplied by the compiler.
use super::{AotOptions, AsyncImportMapping, CompileError, CompileResult, Path};
use crate::portable::wasi::Release;
use std::borrow::Cow;
use wit_parser::{PackageId, Resolve, ResolveError, ResolveErrorKind, WorldId, WorldItem};

pub(super) fn application(path: &Path) -> CompileResult<(Resolve, PackageId)> {
    crate::build_cache::inputs::tree(path);
    let mut embedded = Resolve::new();
    loop {
        // A failed push can leave a partially linked graph. Restart from the
        // verified dependencies, never the failed application.
        let mut resolve = embedded.clone();
        match resolve.push_path(path) {
            Ok((package, _)) => return Ok((resolve, package)),
            Err(error) => {
                if let Some(ResolveErrorKind::PackageNotFound { requested, .. }) =
                    error.downcast_ref::<ResolveError>().map(ResolveError::kind)
                {
                    let release = Release::load().map_err(|e| CompileError::Wit(e.message))?;
                    if release.contains(requested)
                        && !embedded.package_names.contains_key(requested)
                    {
                        release
                            .add(&mut embedded, requested)
                            .map_err(|e| CompileError::Wit(e.message))?;
                        continue;
                    }
                }
                let message = format!("Failed to resolve WIT {}: {error:#}", path.display());
                return Err(if error.downcast_ref::<std::io::Error>().is_some() {
                    CompileError::Io(message)
                } else {
                    CompileError::Wit(message)
                });
            }
        }
    }
}

// The CLI and project format use one explicit path-to-var mapping for WASI.
// The selected interface decides which calls suspend. Leave all names and
// duplicates for the ordinary authority and signature checks.
pub(super) fn bindings<'a>(
    resolve: &Resolve,
    world: WorldId,
    options: &'a AotOptions,
) -> CompileResult<Cow<'a, AotOptions>> {
    let mut result = Cow::Borrowed(options);
    if options.imports.is_empty() {
        return Ok(result);
    }
    let release = Release::load().map_err(|e| CompileError::Wit(e.message))?;
    for (key, item) in &resolve.worlds[world].imports {
        let WorldItem::Interface { id, .. } = item else {
            continue;
        };
        let interface = &resolve.interfaces[*id];
        let Some(package) = interface.package else {
            continue;
        };
        if !release.contains(&resolve.packages[package].name) {
            continue;
        }
        let prefix = resolve.name_world_key(key);
        for (name, function) in &interface.functions {
            if !function.kind.is_async() {
                continue;
            }
            let path = format!("{prefix}#{name}");
            if options.imports.iter().any(|(mapped, _)| *mapped == path) {
                let options = result.to_mut();
                options.imports.retain(|(mapped, source)| {
                    if *mapped != path {
                        return true;
                    }
                    options.async_imports.push(AsyncImportMapping {
                        wit_name: mapped.clone(),
                        source: source.clone(),
                    });
                    false
                });
            }
        }
    }
    Ok(result)
}
