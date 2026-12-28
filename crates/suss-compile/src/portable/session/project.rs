//! Deterministic native project selection over the ordinary compiled AOT pipeline.
use crate::{
    CompileError, CompileResult,
    portable_aot::{self, SourceInput},
    portable_repl::read_script_forms,
};
use crate::{
    SussConfig,
    portable::{
        modules,
        resolve::{self, Phase},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn source(path: PathBuf) -> CompileResult<(SourceInput, Option<String>)> {
    let text = crate::portable::memory::read_source(&path)
        .map_err(|error| CompileError::Io(format!("Failed to read {}: {error}", path.display())))?;
    crate::build_cache::inputs::file(&path, text.as_bytes());
    let forms = read_script_forms(&text)
        .map_err(|error| CompileError::Parse(format!("{}: {error}", path.display())))?;
    let declaration = modules::project_namespace_source(&forms)
        .map_err(|error| CompileError::Semantic(format!("{}: {error}", path.display())))?;
    let (namespace, world) =
        declaration.map_or((None, None), |(namespace, world)| (Some(namespace), world));
    Ok((
        SourceInput {
            source: text,
            path: Some(path),
            forms,
            namespace,
        },
        world,
    ))
}

fn collect(
    path: &Path,
    libraries: &BTreeSet<&Path>,
    directories: &mut BTreeSet<PathBuf>,
    files: &mut BTreeSet<PathBuf>,
) -> CompileResult<()> {
    if crate::build_cache::inputs::skipped(path) {
        return Ok(());
    }
    crate::build_cache::inputs::probe(path);
    let path = std::fs::canonicalize(path).map_err(|error| {
        CompileError::Io(format!(
            "Failed to resolve source path {}: {error}",
            path.display()
        ))
    })?;
    if libraries.contains(path.as_path()) { return Ok(()); }
    if path.is_dir() {
        if !directories.insert(path.clone()) {
            return Ok(());
        }
        crate::build_cache::inputs::directory(&path);
        let mut entries = std::fs::read_dir(&path)
            .map_err(|error| {
                CompileError::Io(format!("Failed to read {}: {error}", path.display()))
            })?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| CompileError::Io(error.to_string()))?;
        entries.sort();
        for entry in entries {
            collect(&entry, libraries, directories, files)?;
        }
    } else if matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("sus" | "cljs" | "cljc")
    ) {
        files.insert(path);
    }
    Ok(())
}

// Resolve existing symlinks and lexical aliases even when an output or its
// parent directories do not exist yet. This is a preflight identity only;
// publication continues to use the configured path.
fn output_identity(path: &Path) -> CompileResult<PathBuf> {
    output_identity_with_links(path, 0)
}
fn output_identity_with_links(path: &Path, links: usize) -> CompileResult<PathBuf> {
    if links >= 40 {
        return Err(CompileError::Config(format!(
            "Too many output symlinks: {}",
            path.display()
        )));
    }
    let absolute = std::env::current_dir()
        .map_err(|error| CompileError::Io(format!("Failed to resolve output directory: {error}")))?
        .join(path);
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            component => {
                resolved.push(component.as_os_str());
                match std::fs::canonicalize(&resolved) {
                    Ok(path) => resolved = path,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        // canonicalize cannot follow a link whose target is not
                        // present yet, although publication would follow it.
                        if let Ok(target) = std::fs::read_link(&resolved) {
                            let target = resolved.parent().unwrap_or(Path::new("/")).join(target);
                            resolved = output_identity_with_links(&target, links + 1)?;
                        }
                    }
                    Err(error) => {
                        return Err(CompileError::Io(format!(
                            "Failed to resolve output {}: {error}",
                            resolved.display()
                        )));
                    }
                }
            }
        }
    }
    Ok(resolved)
}

/// Recheck on cache hits too. A browser directory owns its subtree and a
/// component file cannot be an ancestor of any other output.
pub fn validate_outputs<'a>(config: &SussConfig, names: impl Iterator<Item = &'a String>) -> CompileResult<()> {
    let mut outputs = BTreeMap::<PathBuf, &String>::new();
    for name in names {
        let path = config.output_path(name)?;
        let identity = output_identity(&path)?;
        if let Some((_, previous)) = outputs.iter().find(|(other, _)| {
            identity.starts_with(other) || other.starts_with(&identity)
        }) {
            return Err(CompileError::Config(format!(
                "Project worlds {previous} and {name} share output {}",
                path.display()
            )));
        }
        outputs.insert(identity, name);
    }
    Ok(())
}

/// Compile all selected worlds before the caller replaces any output artifact.
/// Each world has an isolated compiled Macro session and one staged Runtime
/// catalog. Source targets, explicit entries and dependencies share header rules.
pub fn compile_project(
    config: &SussConfig,
    selected: Option<&str>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_typed(config, selected).map_err(|error| error.to_string())
}

pub(crate) fn compile_project_typed(
    config: &SussConfig,
    selected: Option<&str>,
) -> CompileResult<BTreeMap<String, Vec<u8>>> {
    compile_project_typed_with_compile_fuel(config, selected, None, None, None, &Default::default())
}

/// Apply the explicit compilation limit to the existing compilation session for each selected world.
pub fn compile_project_with_compile_fuel(
    config: &SussConfig, selected: Option<&str>, compile_fuel: Option<u64>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_typed_with_compile_fuel(config, selected, compile_fuel, None, None, &Default::default())
        .map_err(|error| error.to_string())
}

/// As `compile_project_with_compile_fuel`, optionally merging and optimizing
/// each world's component with Binaryen (ADR-0005).
pub fn compile_project_with_options(
    config: &SussConfig, selected: Option<&str>, compile_fuel: Option<u64>, optimize: bool,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_with_optimize(
        config,
        selected,
        compile_fuel,
        optimize.then(|| Some(crate::portable::aot::optimize::OptimizeConfig::default())),
    )
}

/// Compile a project with an optional CLI Binaryen optimization override (`#379`).
/// - `None`: use each world's `:optimize` override, falling back to `config.optimize`.
/// - `Some(None)`: explicitly disable optimization for all worlds (`--no-optimize`).
/// - `Some(Some(cfg))`: override all worlds with `cfg`.
pub fn compile_project_with_optimize(
    config: &SussConfig,
    selected: Option<&str>,
    compile_fuel: Option<u64>,
    optimize_override: Option<Option<crate::portable::aot::optimize::OptimizeConfig>>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_with_core_policy(config, selected, compile_fuel, optimize_override, None)
}

/// Apply a single explicit bootstrap policy across the selected WIT worlds.
pub fn compile_project_with_core_policy(
    config: &SussConfig,
    selected: Option<&str>,
    compile_fuel: Option<u64>,
    optimize_override: Option<Option<crate::portable::aot::optimize::OptimizeConfig>>,
    prune_core: Option<bool>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_with_link_options(config, selected, compile_fuel, optimize_override, prune_core, &Default::default())
}

pub fn compile_project_with_link_options(
    config: &SussConfig,
    selected: Option<&str>,
    compile_fuel: Option<u64>,
    optimize_override: Option<Option<crate::portable::aot::optimize::OptimizeConfig>>,
    prune_core: Option<bool>,
    link: &crate::portable::aot::LinkOptions,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    compile_project_typed_with_compile_fuel(config, selected, compile_fuel, optimize_override, prune_core, link)
        .map_err(|error| error.to_string())
}

fn compile_project_typed_with_compile_fuel(
    config: &SussConfig,
    selected: Option<&str>,
    compile_fuel: Option<u64>,
    optimize_override: Option<Option<crate::portable::aot::optimize::OptimizeConfig>>,
    prune_core: Option<bool>,
    link: &crate::portable::aot::LinkOptions,
) -> CompileResult<BTreeMap<String, Vec<u8>>> {
    let _memory = crate::portable::memory::operation().map_err(|e| CompileError::Config(e.message))?;
    if !config.deps.is_empty() {
        return Err(CompileError::Unsupported("Published project dependency loading remains unimplemented; project :deps cannot be ignored".into()));
    }
    let worlds = if let Some(name) = selected {
        let world = config.worlds.get(name).ok_or_else(|| {
            let mut names = config.worlds.keys().cloned().collect::<Vec<_>>();
            names.sort();
            CompileError::Config(format!(
                "World '{name}' not found in the project. Available: {names:?}"
            ))
        })?;
        BTreeMap::from([(name.to_owned(), world)])
    } else {
        config
            .worlds
            .iter()
            .map(|(name, world)| (name.clone(), world))
            .collect()
    };
    validate_outputs(config, worlds.keys())?;
    let mut discovered = BTreeMap::<String, Vec<SourceInput>>::new();
    if worlds.values().any(|world| world.namespace.is_none()) {
        let mut files = BTreeSet::new();
        let mut directories = BTreeSet::new();
        let project = config.discovery_paths.as_ref().unwrap_or(&config.src_paths);
        let libraries = config.src_paths.iter().filter(|p| !project.contains(p))
            .map(PathBuf::as_path).collect::<BTreeSet<_>>();
        for root in project {
            collect(root, &libraries, &mut directories, &mut files)?;
        }
        for path in files {
            let (input, target) = source(path)?;
            if let Some(target) = target {
                discovered.entry(target).or_default().push(input);
            }
        }
    }
    let mut result = BTreeMap::new();
    for (name, world) in worlds {
        let target_name = world.source_world.as_ref().unwrap_or(&name);
        let explicit;
        let inputs: &[SourceInput] = if let Some(namespace) = &world.namespace {
            let path = resolve::locate_source(namespace, &config.src_paths, 0..0)
                .map_err(|error| CompileError::Semantic(error.to_string()))?;
            let (input, target) = source(path.clone())?;
            modules::validate_namespace_source(namespace, &input.forms, Phase::Runtime)
                .map_err(|error| CompileError::Semantic(format!("{}: {error}", path.display())))?;
            if target.as_ref().is_some_and(|target| target != target_name) {
                return Err(CompileError::Config(format!(
                    "Namespace {namespace} targets {}, not selected project world {target_name}",
                    target.unwrap()
                )));
            }
            explicit = [input];
            &explicit
        } else {
            discovered.get(target_name).ok_or_else(|| {
                CompileError::Config(format!(
                    "No source files found with (gen-world {target_name}) for world '{name}'"
                ))
            })?
        };
        for input in inputs {
            let namespace = input
                .namespace
                .as_deref()
                .expect("selected project namespace");
            let canonical = resolve::locate_source(namespace, &config.src_paths, 0..0)
                .map_err(|error| CompileError::Semantic(error.to_string()))?;
            if input.path.as_ref() != Some(&canonical) {
                return Err(CompileError::Semantic(format!(
                    "Declared namespace {namespace} does not match source path {}",
                    input.path.as_ref().unwrap().display()
                )));
            }
        }
        let world_opt = match optimize_override {
            Some(explicit) => explicit,
            None => match world.optimize {
                Some(per_world) => per_world,
                None => config.optimize,
            },
        };
        let mut selection = world.link.with_overrides(link);
        if let Some(report) = &mut selection.report {
            report.build = Some(name.clone());
        }
        let bytes = portable_aot::compile_inputs_with_options(
            inputs,
            &config.wit_path(&name)?,
            world.wit_world.as_deref(),
            &config.src_paths,
            &portable_aot::AotOptions {
                exports: world.exports.clone(),
                imports: world.imports.clone(),
                infer_async_imports: true,
                compile_fuel,
                optimize: world_opt.is_some(),
                optimize_config: world_opt,
                browser: world.browser,
                prune_core,
                link: selection,
                ..Default::default()
            },
            world.wasi_imports,
        )?;
        result.insert(name, bytes);
    }
    Ok(result)
}
