use super::{Diagnostic, canonical, valid_namespace};
use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
};

/// Locate one source across all supported extensions/roots. Never pick by search order.
/// Canonical paths deduplicate the same file reached through multiple roots.
pub fn locate_source(
    namespace: &str,
    roots: &[impl AsRef<Path>],
    span: Range<usize>,
) -> Result<PathBuf, Diagnostic> {
    Ok(locate_source_with_root(namespace, roots, span)?.path)
}

/// Preserve the actual namespace lookup, including the spelling before symlink resolution.
#[derive(Debug)]
pub struct LocatedSource {
    pub path: PathBuf,
    pub root_index: usize,
    pub relative_path: PathBuf,
}

pub fn locate_source_with_root(
    namespace: &str,
    roots: &[impl AsRef<Path>],
    span: Range<usize>,
) -> Result<LocatedSource, Diagnostic> {
    find(namespace, roots, span.clone())?.ok_or_else(|| Diagnostic {
        span,
        message: missing_source(namespace, roots),
    })
}

/// The library that supplies each source root, for errors about its files.
static LIBRARIES: std::sync::Mutex<BTreeMap<PathBuf, String>> = std::sync::Mutex::new(BTreeMap::new());

/// Name the library whose sources are under `root` in error messages.
pub fn name_source_root(root: PathBuf, library: String) {
    LIBRARIES.lock().unwrap_or_else(|error| error.into_inner()).insert(root, library);
}

/// Say when the namespace exists, but only as source for another Clojure.
pub(crate) fn missing_source(namespace: &str, roots: &[impl AsRef<Path>]) -> String {
    let namespace = canonical(namespace);
    let file = namespace.replace('.', "/").replace('-', "_");
    let missing = format!("No source for namespace {namespace}");
    match namespace {
        "clojure.core.async" => return format!("{missing}. Suss's channels and go blocks are in suss.core.async"),
        "clojure.spec.test.alpha" => return format!("{missing}. Suss has clojure.spec.alpha, but can't instrument or check functions"),
        _ => {}
    }
    let has = |root: &Path, extension: &str| root.join(format!("{file}{extension}")).is_file();
    let Some(root) = roots.iter().map(AsRef::as_ref).find(|root| has(root, ".clj") || has(root, ".cljs")) else {
        return missing;
    };
    let (files, source, branch) = match (has(root, ".clj"), has(root, ".cljs")) {
        (true, true) => (format!("{file}.clj and {file}.cljs, which are"), "JVM and ClojureScript", ":clj or :cljs"),
        (true, false) => (format!("{file}.clj, which is"), "JVM", ":clj"),
        _ => (format!("{file}.cljs, which is"), "ClojureScript", ":cljs"),
    };
    let libraries = LIBRARIES.lock().unwrap_or_else(|error| error.into_inner());
    let owner = libraries.get(root).map_or_else(|| root.display().to_string(), String::clone);
    format!("{missing} that Suss can compile. {owner} has only {files} {source} source. \
        Require it in a {branch} branch, or supply a .cljc or .sus file")
}

/// Absence alone permits an embedded-library fallback. Ambiguity, invalid names
/// and filesystem failures remain errors rather than becoming library successes.
pub(crate) fn locate_source_if_present(
    namespace: &str,
    roots: &[impl AsRef<Path>],
    span: Range<usize>,
) -> Result<Option<PathBuf>, Diagnostic> {
    Ok(find(namespace, roots, span)?.map(|entry| entry.path))
}

fn find(
    namespace: &str,
    roots: &[impl AsRef<Path>],
    span: Range<usize>,
) -> Result<Option<LocatedSource>, Diagnostic> {
    valid_namespace(namespace).map_err(|mut error| {
        error.span = span.clone();
        error
    })?;
    let namespace = canonical(namespace);
    let relative = namespace.replace('.', "/").replace('-', "_");
    let mut matches = BTreeMap::new();
    for (root_index, root) in roots.iter().enumerate() {
        for extension in ["sus", "cljc"] {
            let path = root.as_ref().join(format!("{relative}.{extension}"));
            crate::build_cache::inputs::probe(&path);
            match path.canonicalize() {
                Ok(path) if path.is_file() => {
                    matches.entry(path).or_insert_with(|| {
                        (root_index, PathBuf::from(format!("{relative}.{extension}")))
                    });
                }
                Ok(path) => {
                    return Err(Diagnostic {
                        span,
                        message: format!("Namespace source is not a file: {}", path.display()),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match std::fs::symlink_metadata(&path) {
                        Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => {
                            // A missing leaf beneath a broken directory link is
                            // a configured source error, not absent source.
                            for ancestor in path.ancestors().skip(1) {
                                if let Ok(metadata) = std::fs::symlink_metadata(ancestor) {
                                    if metadata.file_type().is_symlink() {
                                        crate::build_cache::inputs::probe(ancestor);
                                        if let Err(error) = ancestor.canonicalize() {
                                            return Err(Diagnostic {
                                                span,
                                                message: format!(
                                                    "Cannot resolve namespace source: {error}"
                                                ),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            return Err(Diagnostic {
                                span,
                                message: format!("Cannot resolve namespace source: {error}"),
                            });
                        }
                    }
                }
                Err(error) => {
                    return Err(Diagnostic {
                        span,
                        message: format!("Cannot resolve namespace source: {error}"),
                    });
                }
            }
        }
    }
    match matches.len() {
        1 => {
            let (path, (root_index, relative_path)) = matches.into_iter().next().unwrap();
            Ok(Some(LocatedSource {
                path,
                root_index,
                relative_path,
            }))
        }
        0 => Ok(None),
        _ => Err(Diagnostic {
            span,
            message: format!(
                "Ambiguous source for namespace {namespace}: {}",
                matches
                    .keys()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }),
    }
}
