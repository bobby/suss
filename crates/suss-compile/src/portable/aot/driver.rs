//! Source files use the same staged compilation as scripts before AOT assembly.
use crate::portable::{self, PreparedFragment, modules::ModuleIdentity, resolve::Phase};
use crate::{
    CompileError, CompileResult,
    portable_macros::CompiledMacros,
    portable_repl::{PreparedScript, prepare_script_compiled_batch, read_script_forms},
    portable_session::{CompilationSnapshot, SessionError},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use suss_reader::Symbol;

mod resource_contexts;
mod retention;
use super::LinkOptions;
mod bindings;
mod wasi;

/// One resolved world or interface import path exposed as a Runtime source var.
#[derive(Debug, Clone)]
pub struct AsyncImportMapping {
    pub wit_name: String,
    pub source: Symbol,
}
/// Explicit source mappings for AOT assembly. By default the caller separates
/// synchronous and asynchronous imports outside the pinned WASI interfaces.
#[derive(Debug, Clone, Default)]
pub struct AotOptions {
    /// None preserves the shipped compilation budget. Does not configure artifact execution.
    pub compile_fuel: Option<u64>,
    pub exports: Vec<(String, Symbol)>,
    /// Synchronous imports, except where WIT selects dispatch for pinned WASI.
    pub imports: Vec<(String, Symbol)>,
    /// The CLI and project formats have one import table. Classify ordinary
    /// freestanding functions by their WIT declarations in that table too.
    pub infer_async_imports: bool,
    pub async_imports: Vec<AsyncImportMapping>,
    /// Merge the component's modules and optimize them with Binaryen
    /// (ADR-0005). Needs a separately installed Binaryen.
    pub optimize: bool,
    /// Generate browser output. Imported and suspending worlds retain their
    /// module boundaries under optimization, including async continuations.
    pub browser: bool,
    /// Specialize the Runtime bootstrap for this WIT world. Defaults to
    /// enabled for browser output and disabled for other targets.
    pub prune_core: Option<bool>,
    /// Whole-program source linking and explicit retention.
    pub link: LinkOptions,
    /// Optional explicit Binaryen settings (`--opt-level`, `--closed-world`, `#379`).
    /// When `Some`, takes precedence over `optimize`.
    pub optimize_config: Option<portable::aot::optimize::OptimizeConfig>,
}

impl AotOptions {
    pub fn effective_optimize(&self) -> Option<portable::aot::optimize::OptimizeConfig> {
        self.optimize_config
            .or_else(|| self.optimize.then(portable::aot::optimize::OptimizeConfig::default))
    }
}

/// Compile through the normal staged source pipeline with canonical imports.
/// Selected synchronous and asynchronous mappings share ordered initialization
/// of source and dependency fragments.
pub fn compile_file_with_options(
    source_path: &Path,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    options: &AotOptions,
) -> Result<Vec<u8>, String> {
    (|| -> CompileResult<Vec<u8>> {
        let source = crate::portable::memory::read_source(source_path).map_err(|error| {
            CompileError::Io(format!("Failed to read {}: {error}", source_path.display()))
        })?;
        crate::build_cache::inputs::file(source_path, source.as_bytes());
        let forms = read_script_forms(&source)
            .map_err(|error| CompileError::Parse(format!("{}: {error}", source_path.display())))?;
        compile_inputs_with_options(
            &[SourceInput {
                source,
                path: Some(source_path.to_owned()),
                forms,
                namespace: None,
            }],
            wit_path,
            wit_world,
            source_paths,
            options,
            false,
        )
    })()
    .map_err(|error| error.to_string())
}

/// An immutable, already selected and validated project input.
pub(crate) struct SourceInput {
    pub(crate) source: String,
    pub(crate) path: Option<PathBuf>,
    pub(crate) forms: Vec<suss_reader::forms::Form>,
    pub(crate) namespace: Option<String>,
}

/// Resolve the selected WIT graph and compile source through isolated compiled
/// macros, without executing any Runtime initializer in the compiler host.
pub fn compile_file(
    source_path: &Path,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
) -> Result<Vec<u8>, String> {
    compile_file_with_options(
        source_path,
        wit_path,
        wit_world,
        source_paths,
        &AotOptions {
            exports: mappings.to_vec(),
            ..Default::default()
        },
    )
}

pub(crate) fn compile_file_typed_with_compile_fuel(
    source_path: &Path,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
    compile_fuel: Option<u64>,
) -> CompileResult<Vec<u8>> {
    compile_input_with_options(
        source_path,
        wit_path,
        wit_world,
        source_paths,
        &AotOptions { exports: mappings.to_vec(), compile_fuel, ..Default::default() },
        None,
    )
}

/// Compile a validated entry namespace to the pinned official command profile.
pub fn compile_main(
    source_path: &Path,
    namespace: &str,
    source_paths: &[PathBuf],
) -> Result<Vec<u8>, String> {
    compile_main_with_compile_fuel(source_path, namespace, source_paths, None)
}

/// Explicit compilation-only override; generated Runtime execution is unchanged.
pub fn compile_main_with_compile_fuel(
    source_path: &Path,
    namespace: &str,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
) -> Result<Vec<u8>, String> {
    compile_main_with_link_options(source_path, namespace, source_paths, compile_fuel, &LinkOptions::default())
}

pub fn compile_main_with_link_options(
    source_path: &Path,
    namespace: &str,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
    link: &LinkOptions,
) -> Result<Vec<u8>, String> {
    let source = crate::portable::memory::read_source(source_path)
        .map_err(|error| format!("Failed to read {}: {error}", source_path.display()))?;
    crate::build_cache::inputs::file(source_path, source.as_bytes());
    compile_main_source(
        &source, Some(source_path.to_owned()), namespace, source_paths, compile_fuel, link,
    )
}

/// Compile source text to the same official command profile as file mode.
/// Namespace validation precedes effectful Macro-session preparation; Runtime
/// initialization remains deferred to the resulting command artifact.
pub(crate) fn compile_main_source_with_compile_fuel(
    source: &str,
    path: Option<PathBuf>,
    namespace: &str,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
) -> Result<Vec<u8>, String> {
    compile_main_source(source, path, namespace, source_paths, compile_fuel, &LinkOptions::default())
}

fn compile_main_source(
    source: &str,
    path: Option<PathBuf>,
    namespace: &str,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
    link: &LinkOptions,
) -> Result<Vec<u8>, String> {
    link.validate()?;
    let _memory = portable::memory::operation().map_err(|e| e.to_string())?;
    let forms = read_script_forms(source).map_err(|error| error.to_string())?;
    portable::modules::validate_namespace_source(namespace, &forms, Phase::Runtime)
        .map_err(|error| error.to_string())?;
    let mut fragments = prepare_inputs_with_hints(
        &[SourceInput {
            source: source.to_owned(),
            path,
            forms,
            namespace: Some(namespace.to_owned()),
        }],
        source_paths,
        true, &[], compile_fuel, true, Default::default(), None, link,
    )
    .map_err(|error| error.to_string())?;
    // The ABI passes positional user arguments. A compiled Suss entry
    // binds the same values for helpers that read *command-line-args*.
    // Resolve -main through the prepared namespace, never by interpolating
    // user input into source or evaluating its initializers a second time.
    let mut env = fragments.last().expect("command includes core").environment.clone();
    let mut entry = String::from("suss.internal.command");
    while env.declared_namespaces(Phase::Runtime).any(|ns| ns == entry) {
        entry.push('_');
    }
    env.enter_namespace(Phase::Runtime, &entry).map_err(|e| e.to_string())?;
    env.refer(Phase::Runtime, "command-main", namespace, "-main")
        .map_err(|e| e.to_string())?;
    let adapter = portable::prepare_fragment(
        include_str!("command-entry.sus"), &env, Phase::Runtime,
    ).map_err(|e| e.to_string())?;
    fragments.push(adapter);
    let local = link.for_assembly();
    if link.enabled() {
        // The generated entry is declared by the adapter, after the
        // application environment was snapshotted.
        let env = &fragments.last().unwrap().environment;
        let run = env.resolve(Phase::Runtime, &Symbol::namespaced(&entry, "run"), 0..0)
            .map_err(|e| e.to_string())?.global().clone();
        let exit = env.resolve(Phase::Runtime, &Symbol::namespaced("wasi.cli", "exit-with-code"), 0..0)
            .map_err(|e| e.to_string())?.global().clone();
        let report = env.resolve(Phase::Runtime, &Symbol::namespaced("suss.core", portable::command::REPORT), 0..0)
            .map_err(|e| e.to_string())?.global().clone();
        super::prune::specialize(&mut fragments, &mut [], [&run, &exit, &report].into_iter(), &local)
            .map_err(|e| e.to_string())?;
    }
    let bytes = portable::command::component_with_exit(
        &fragments,
        &Symbol::namespaced(&entry, "run"),
        &Symbol::namespaced("wasi.cli", "exit-with-code"),
    )
    .map_err(|error| error.to_string())?;
    let bytes = if link.enabled() { super::runtime::specialize(bytes)? } else { bytes };
    link.publish(&local, bytes)
}

/// Resolve one namespace source and validate its declaration before constructing
/// a Macro session. The exact validated text is also the compiled input.
pub fn compile_namespace(
    namespace: &str,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
) -> Result<Vec<u8>, String> {
    compile_namespace_typed(namespace, wit_path, wit_world, source_paths, mappings)
        .map_err(|error| error.to_string())
}

/// Namespace selection and validation with explicit AOT compilation options.
pub fn compile_namespace_with_options(
    namespace: &str,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    options: &AotOptions,
) -> Result<Vec<u8>, String> {
    let path = portable::resolve::locate_source(namespace, source_paths, 0..0)
        .map_err(|error| error.to_string())?;
    compile_input_with_options(&path, wit_path, wit_world, source_paths, options, Some(namespace))
        .map_err(|error| error.to_string())
}

pub(crate) fn compile_namespace_typed(
    namespace: &str,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
) -> CompileResult<Vec<u8>> {
    let path = portable::resolve::locate_source(namespace, source_paths, 0..0)
        .map_err(|error| CompileError::Semantic(error.to_string()))?;
    compile_input(
        &path,
        wit_path,
        wit_world,
        source_paths,
        mappings,
        Some(namespace),
    )
}

fn compile_input(
    source_path: &Path,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
    namespace: Option<&str>,
) -> CompileResult<Vec<u8>> {
    compile_input_with_options(source_path, wit_path, wit_world, source_paths,
        &AotOptions { exports: mappings.to_vec(), ..Default::default() }, namespace)
}

fn compile_input_with_options(
    source_path: &Path,
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    options: &AotOptions,
    namespace: Option<&str>,
) -> CompileResult<Vec<u8>> {
    let source = crate::portable::memory::read_source(source_path).map_err(|error| {
        CompileError::Io(format!("Failed to read {}: {error}", source_path.display()))
    })?;
    crate::build_cache::inputs::file(source_path, source.as_bytes());
    let forms = read_script_forms(&source)
        .map_err(|error| CompileError::Parse(format!("{}: {error}", source_path.display())))?;
    if let Some(namespace) = namespace {
        portable::modules::validate_namespace_source(namespace, &forms, Phase::Runtime).map_err(
            |error| CompileError::Semantic(format!("{}: {error}", source_path.display())),
        )?;
    }
    compile_inputs_with_options(
        &[SourceInput {
            source,
            path: Some(source_path.to_owned()),
            forms,
            namespace: namespace.map(str::to_owned),
        }],
        wit_path,
        wit_world,
        source_paths,
        options,
        false,
    )
}

pub(crate) fn compile_inputs_typed(
    inputs: &[SourceInput],
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    mappings: &[(String, Symbol)],
) -> CompileResult<Vec<u8>> {
    compile_inputs_with_options(
        inputs,
        wit_path,
        wit_world,
        source_paths,
        &AotOptions {
            exports: mappings.to_vec(),
            ..Default::default()
        },
        false,
    )
}

pub(crate) fn compile_inputs_with_options(
    inputs: &[SourceInput],
    wit_path: &Path,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    options: &AotOptions,
    wasi_imports: bool,
) -> CompileResult<Vec<u8>> {
    let _memory = portable::memory::operation()
        .map_err(|e| CompileError::Semantic(e.to_string()))?;
    let (mut resolve, package) = wasi::application(wit_path)?;
    let world = resolve
        .select_world(&[package], wit_world)
        .map_err(|error| CompileError::Wit(format!("Failed to select WIT world: {error:#}")))?;
    let options = wasi::bindings(&resolve, world, options, wasi_imports)?;
    let options = options.as_ref();
    resource_contexts::select_import_identities(&mut resolve, world)?;
    resource_contexts::select_export_identities(&mut resolve, world);
    let resource_symbols = portable::aot::resource_api_symbols(&resolve, world)
        .map_err(|error| CompileError::Unsupported(error.to_string()))?;
    if resource_symbols.iter().any(|symbol| symbol.namespace.as_deref() == Some("suss.error-context"))
        && options.imports.iter().chain(&options.exports).map(|(_, source)| source)
            .chain(options.async_imports.iter().map(|mapping| &mapping.source))
            .any(|source| source.namespace.as_deref() == Some("suss.error-context"))
    {
        return Err(CompileError::Semantic(
            "WIT mappings cannot replace error-context lifetime bindings".into(),
        ));
    }
    for (symbol, kind) in [
        (portable::aot::endpoints::read_symbol(), "future"),
        (portable::aot::endpoints::stream_read_symbol(), "stream"),
    ] {
        if resource_symbols.contains(&symbol)
            && options.imports.iter().chain(&options.exports).map(|(_, source)| source)
                .chain(options.async_imports.iter().map(|mapping| &mapping.source))
                .any(|source| source.namespace == symbol.namespace)
        {
            return Err(CompileError::Semantic(format!(
                "WIT mappings cannot replace typed {kind} operations"
            )));
        }
    }
    options.link.validate().map_err(CompileError::Semantic)?;
    let local = options.link.for_assembly();
    let prune = if options.link.enabled() || options.link.tree_shake == Some(false) {
        options.link.enabled()
    } else {
        options.prune_core.unwrap_or(options.browser)
    }.then_some(&local);
    let requested = options.effective_optimize();
    let separate = options.browser && requested.is_some() &&
        (!options.async_imports.is_empty() || !options.imports.is_empty() ||
            !resource_symbols.is_empty() || portable::aot::has_async_exports(&resolve, world));
    let merge_sources = requested.is_some_and(|config| config.merge_sources);
    if merge_sources && !separate {
        return Err(CompileError::Unsupported(
            "--merge-sources requires an imported or async browser world".into(),
        ));
    }
    if separate && requested.is_some_and(|config| config.closed_world) {
        return Err(CompileError::Unsupported(
            "--closed-world requires merged modules and cannot optimize separate browser modules".into(),
        ));
    }
    let opt_config = requested.filter(|_| !separate);
    let finish = |bytes| {
        // Binaryen already eliminates unreachable functions after merging.
        let bytes = if options.link.enabled() && opt_config.is_none() {
            super::runtime::specialize(bytes).map_err(CompileError::Component)?
        } else { bytes };
        let bytes = match requested.filter(|_| options.browser) {
            Some(config) => portable::aot::optimize::browser::finish(bytes, config, separate)
                .map_err(CompileError::Component),
            None => Ok(bytes),
        }?;
        options.link.publish(&local, bytes).map_err(CompileError::Component)
    };
    let standalone_owned = options.async_imports.is_empty()
        && portable::aot::has_owned_async_exports(&resolve, world)
            .map_err(|error| CompileError::Unsupported(error.to_string()))?;
    // Preserve the supported optimized non-suspending route. Pending source
    // tasks use the unoptimized continuation profile, as async imports do.
    let standalone_ordinary = options.async_imports.is_empty() && !standalone_owned
        && opt_config.is_none() && portable::aot::has_async_exports(&resolve, world);
    let standalone_async = standalone_owned || standalone_ordinary;
    if options.async_imports.is_empty() && !standalone_async {
        // Root export shorthand may still be inferred after source preparation,
        // but an explicit path is already authoritative and can be checked now.
        let selected = portable::aot::async_world::functions(&resolve, world, false);
        let mut seen = BTreeSet::new();
        for (path, _) in &options.exports {
            if !selected.iter().any(|function| function.path == *path) {
                return Err(CompileError::ExportMismatch("Unknown WIT export mapping".into()));
            }
            if !seen.insert(path) {
                return Err(CompileError::ExportMismatch(format!(
                    "WIT export {path} needs exactly one explicit Suss var mapping"
                )));
            }
        }
        if opt_config.is_some() && (!options.imports.is_empty() || !resource_symbols.is_empty()) {
            return Err(CompileError::Unsupported("Synchronous import mappings currently require the unoptimized synchronous-import route".into()));
        }
        portable::aot::validate_import_boundary(&resolve, world, &options.imports)
            .map_err(|error| CompileError::Unsupported(error.to_string()))?;
        // Only freestanding root functions can use retained ^:export metadata.
        // Keep unsupported schema diagnostics ahead of missing mappings.
        if let Some(missing) = selected.iter().find(|f| !f.is_root() && !seen.contains(&f.path)) {
            return Err(CompileError::ExportMismatch(format!(
                "WIT export {} needs exactly one explicit Suss var mapping", missing.path
            )));
        }
        let mut imported = options.imports.iter().map(|(_, source)| source.clone()).collect::<Vec<_>>();
        imported.extend(resource_symbols);
        for source in &imported {
            let namespace = source.namespace.as_deref().expect("validated import namespace");
            if portable::resolve::locate_source_if_present(namespace, source_paths, 0..0)
                .map_err(|error| CompileError::Semantic(error.to_string()))?.is_some() {
                return Err(CompileError::Semantic(format!("Host namespace {namespace} is owned by a source module; import mapping would hide its initialization")));
            }
        }
        let hints = export_param_hints(&resolve, world, &options.exports);
        let fragments = prepare_inputs_with_hints(inputs, source_paths, false, &imported, options.compile_fuel, true, hints, Some((&resolve, world)), &options.link)
            .map_err(|error| CompileError::Semantic(error.to_string()))?;
        let mappings = portable::aot::source_export_mappings(&fragments, &resolve, world, &options.exports)
            .map_err(|error| CompileError::ExportMismatch(error.to_string()))?;
        return finish(portable::aot::component::assemble(
            fragments, &resolve, world, &mappings, &options.imports, opt_config, prune, merge_sources,
        )
        .map_err(|error| CompileError::Component(error.to_string()))?);
    }
    if opt_config.is_some() {
        return Err(CompileError::Unsupported(
            "--optimize doesn't support async imports yet".into(),
        ));
    }
    // Validate every selected mapping and schema before source Macro effects.
    let selected = portable::aot::async_world::selected_group(&resolve, world)
        .map_err(|error| CompileError::Unsupported(error.to_string()))?;
    portable::aot::async_data::check_declarations(&resolve, world)
        .map_err(|error| CompileError::Unsupported(error.to_string()))?;
    // Only the legacy standalone profile supports retained ^:export shorthand.
    // Validate all known mappings and every selected schema before expansion;
    // infer missing world-function declarations from the prepared source later.
    if options.exports.iter().any(|(path, _)| !selected.exports.iter().any(|export| export.path == *path)) {
        return Err(CompileError::ExportMismatch("Async export mapping does not name the selected callable path exactly once".into()));
    }
    if (!standalone_ordinary && options.exports.len() != selected.exports.len())
        || options.exports.len() > selected.exports.len() {
        return Err(CompileError::ExportMismatch("Async export mappings must name every selected callable exactly once".into()));
    }
    let mut export_symbols = Vec::new();
    for export in &selected.exports {
        let matches = options.exports.iter().filter(|(path, _)| *path == export.path).collect::<Vec<_>>();
        if matches.len() != 1 && !(matches.is_empty() && standalone_ordinary && export.is_root()) {
            return Err(CompileError::ExportMismatch("Async export mapping does not name the selected callable path exactly once".into()));
        }
        if let Some((_, source)) = matches.first() {
            if source.namespace.as_deref().is_none_or(str::is_empty) || source.name.is_empty() {
                return Err(CompileError::Semantic("Async exports require qualified source vars".into()));
            }
            export_symbols.push(source.clone());
        }
        match export.wit.kind {
            wit_parser::FunctionKind::AsyncFreestanding | wit_parser::FunctionKind::AsyncStatic(_) | wit_parser::FunctionKind::AsyncMethod(_) => portable::aot::async_data::check_export_in_world(&resolve, world, export.wit),
            wit_parser::FunctionKind::Freestanding => portable::aot::async_data::check_values_in_world(&resolve, world, export.wit),
            wit_parser::FunctionKind::Constructor(_) | wit_parser::FunctionKind::Method(_) | wit_parser::FunctionKind::Static(_) => portable::aot::sync_imports::check(&resolve, world, export.wit),
        }.map_err(|error| CompileError::Unsupported(error.to_string()))?;
    }
    let configured = options.async_imports.iter().map(|mapping| (mapping.wit_name.clone(), mapping.source.clone(), true))
        .chain(options.imports.iter().map(|(path, source)| (path.clone(), source.clone(), false))).collect::<Vec<_>>();
    if configured.len() != selected.imports.len() {
        return Err(CompileError::Semantic("Async import mappings must name every selected callable path exactly once".into()));
    }
    let mut mappings = Vec::new();
    let mut source_vars = std::collections::BTreeSet::new();
    for import in &selected.imports {
        let matches = configured.iter().filter(|(path,_,_)| *path == import.path).collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(CompileError::Semantic("Async import mapping does not name the selected callable path exactly once".into()));
        }
        let (_, source, asynchronous) = matches[0];
        if *asynchronous {
            portable::aot::async_data::check_in_world(&resolve, world, import.wit)
                .map_err(|error| CompileError::Unsupported(error.to_string()))?;
        } else {
            portable::aot::sync_imports::check(&resolve, world, import.wit)
                .map_err(|error| CompileError::Unsupported(error.to_string()))?;
        }
        let namespace = source.namespace.as_deref().filter(|name| !name.is_empty())
            .ok_or_else(|| CompileError::Semantic("Async import source mapping must be namespace-qualified".into()))?;
        if source.name.is_empty()
            || export_symbols.contains(&source) || !source_vars.insert((namespace.to_owned(), source.name.clone()))
            || matches!(namespace, "suss.core" | "cljs.core" | "clojure.core") {
            return Err(CompileError::Semantic("Async mappings require distinct qualified source vars outside core imports".into()));
        }
        if !resource_symbols.is_empty() && namespace == "suss.resource" {
            return Err(CompileError::Semantic("WIT mappings cannot replace resource lifetime bindings".into()));
        }
        if portable::resolve::locate_source_if_present(namespace, source_paths, 0..0)
            .map_err(|error| CompileError::Semantic(error.to_string()))?.is_some() {
            return Err(CompileError::Semantic(format!("Async host namespace {namespace} is owned by a source module; import mapping would hide its initialization")));
        }
        mappings.push(source);
    }
    if !resource_symbols.is_empty() && export_symbols.iter().any(|source| source.namespace.as_deref() == Some("suss.resource")) {
        return Err(CompileError::Semantic("WIT mappings cannot replace resource lifetime bindings".into()));
    }
    let mut imported = mappings.iter().map(|source| (*source).clone()).collect::<Vec<_>>();
    for source in &resource_symbols {
        let namespace = source.namespace.as_deref().expect("resource namespace");
        if portable::resolve::locate_source_if_present(namespace, source_paths, 0..0)
            .map_err(|error| CompileError::Semantic(error.to_string()))?.is_some() {
            return Err(CompileError::Semantic(format!("Async host namespace {namespace} is owned by a source module; resource lifetime bindings would hide its initialization")));
        }
    }
    imported.extend(resource_symbols.iter().cloned());
    let mut fragments = prepare_inputs_with_hints(inputs, source_paths, false, &imported, options.compile_fuel, true, Default::default(), Some((&resolve, world)), &options.link)
        .map_err(|error| CompileError::Semantic(error.to_string()))?;
    if standalone_ordinary {
        let inferred = portable::aot::source_export_mappings(&fragments, &resolve, world, &options.exports)
            .map_err(|error| CompileError::ExportMismatch(error.to_string()))?;
        export_symbols = selected.exports.iter().map(|export| {
            let matches = inferred.iter().filter(|(path, _)| *path == export.path).collect::<Vec<_>>();
            if matches.len() != 1 {
                return Err(CompileError::ExportMismatch("Async export requires an explicit mapping or an unambiguous source export declaration".into()));
            }
            let source = matches[0].1.clone();
            if mappings.contains(&&source) || (!resource_symbols.is_empty() && source.namespace.as_deref() == Some("suss.resource")) {
                return Err(CompileError::Semantic("Inferred async export cannot replace imported or resource lifetime bindings".into()));
            }
            Ok(source)
        }).collect::<CompileResult<Vec<_>>>()?;
    }
    let import_globals = mappings.iter().map(|source| fragments[0].cells.iter().find(|cell| {
        cell.phase() == Phase::Runtime && Some(cell.namespace()) == source.namespace.as_deref() && cell.name() == source.name
    }).cloned().ok_or_else(|| CompileError::Semantic("Predeclared async import cell is missing".into())))
        .collect::<Result<Vec<_>, _>>()?;
    let export_globals = export_symbols.iter().map(|source| {
        fragments.iter().rev().flat_map(|fragment| fragment.cells.iter())
            .find(|cell| cell.phase() == Phase::Runtime && Some(cell.namespace()) == source.namespace.as_deref() && cell.name() == source.name)
            .cloned().ok_or_else(|| CompileError::ExportMismatch("Async export requires a literal source namespace definition".into()))
    }).collect::<CompileResult<Vec<_>>>()?;
    finish(portable::command::async_component::component_in_world(
        &mut fragments, prune, merge_sources,
        &resolve,
        world,
        &selected.imports.iter().zip(&import_globals).map(|(import, global)| portable::command::async_component::ImportMapping {
            function: import.wit, global,
        }).collect::<Vec<_>>(),
        &selected.exports.iter().zip(&export_globals).map(|(export, global)| portable::command::async_component::ExportMapping {
            function: export.wit, global,
        }).collect::<Vec<_>>(),
    )
    .map_err(|error| CompileError::Component(error.to_string()))?)
}

/// Prepare a complete source input and its Runtime dependencies without running
/// any Runtime initializer. Only compiled Macro-phase code executes in the host.
/// The returned catalogs are compiler facts, not reconstructed raw-Wasm metadata.
/// Initialize the complete artifact batch through the AOT assemblers: its
/// source fragments require the shared load scope. The catalogs themselves
/// remain reusable by ordinary independent fragment preparation.
pub fn prepare_source(
    source: &str,
    path: Option<PathBuf>,
    source_paths: &[PathBuf],
) -> Result<Vec<PreparedFragment>, SessionError> {
    prepare_source_with_compile_fuel(source, path, source_paths, None)
}

/// Prepare source with an explicit compilation-only allowance; None retains defaults.
pub fn prepare_source_with_compile_fuel(
    source: &str,
    path: Option<PathBuf>,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
) -> Result<Vec<PreparedFragment>, SessionError> {
    // Parse the complete input before constructing the effectful Macro session.
    let forms = read_script_forms(source)?;
    prepare_forms(source, path, source_paths, forms, compile_fuel)
}

/// Prepare a convenience-compiler input with the selected boundary's Runtime APIs.
pub(crate) fn prepare_source_with_bindings(
    source: &str,
    source_paths: &[PathBuf],
    compile_fuel: Option<u64>,
    bindings: &[Symbol],
    resolve: &wit_parser::Resolve,
    world: wit_parser::WorldId,
) -> Result<Vec<PreparedFragment>, SessionError> {
    let forms = read_script_forms(source)?;
    prepare_inputs_with_hints(
        &[SourceInput { source: source.into(), path: None, forms, namespace: None }],
        source_paths,
        false,
        bindings,
        compile_fuel,
        true,
        Default::default(),
        Some((resolve, world)),
        &LinkOptions::default(),
    )
}

fn prepare_forms(
    source: &str,
    path: Option<PathBuf>,
    source_paths: &[PathBuf],
    forms: Vec<suss_reader::forms::Form>,
    compile_fuel: Option<u64>,
) -> Result<Vec<PreparedFragment>, SessionError> {
    prepare_inputs_with_command(
        &[SourceInput {
            source: source.into(),
            path,
            forms,
            namespace: None,
        }],
        source_paths,
        false,
        compile_fuel,
    )
}

fn prepare_inputs(
    inputs: &[SourceInput],
    source_paths: &[PathBuf],
) -> Result<Vec<PreparedFragment>, SessionError> {
    prepare_inputs_with_command(inputs, source_paths, false, None)
}

pub(crate) fn prepare_inputs_with_command(
    inputs: &[SourceInput],
    source_paths: &[PathBuf],
    command: bool,
    compile_fuel: Option<u64>,
) -> Result<Vec<PreparedFragment>, SessionError> {
    prepare_inputs_with_imports(inputs, source_paths, command, &[], compile_fuel, true)
}
/// As an AOT build prepares its inputs, without direct linking, so analyzer
/// output keeps each call's source shape (#360).
pub(crate) fn prepare_inputs_for_analysis(
    inputs: &[SourceInput],
    source_paths: &[PathBuf],
    imports: &[Symbol],
    compile_fuel: Option<u64>,
) -> Result<Vec<PreparedFragment>, SessionError> {
    for symbol in imports {
        let Some(ns) = symbol.namespace.as_deref() else {
            return Err(SessionError::Compile(portable::Diagnostic {
                span: 0..0, message: format!("Expected a qualified Runtime import {symbol}"),
            }));
        };
        if portable::resolve::locate_source_if_present(ns, source_paths, 0..0)
            .map_err(SessionError::Compile)?.is_some() {
            return Err(SessionError::Compile(portable::Diagnostic {
                span: 0..0, message: format!("Host namespace {ns} is owned by a source module"),
            }));
        }
    }
    prepare_inputs_with_imports(inputs, source_paths, false, imports, compile_fuel, false)
}

fn prepare_inputs_with_imports(
    inputs: &[SourceInput],
    source_paths: &[PathBuf],
    command: bool,
    imports: &[Symbol],
    compile_fuel: Option<u64>,
    direct_linking: bool,
) -> Result<Vec<PreparedFragment>, SessionError> {
    prepare_inputs_with_hints(inputs, source_paths, command, imports, compile_fuel, direct_linking, Default::default(), None, &LinkOptions::default())
}

/// The numeric parameters of each explicitly mapped WIT export function, by
/// its var (#385): integers are `^long` and floats `^double` in its fn.
fn export_param_hints(
    resolve: &portable::aot::Resolve,
    world: portable::aot::WorldId,
    exports: &[(String, Symbol)],
) -> std::collections::BTreeMap<(String, String), Vec<Option<bool>>> {
    use wit_parser::{Type, WorldItem};
    let mut hints = std::collections::BTreeMap::new();
    for (key, item) in &resolve.worlds[world].exports {
        let WorldItem::Function(function) = item else { continue };
        let name = resolve.name_world_key(key);
        let Some((_, symbol)) = exports.iter().find(|(export, _)| *export == name) else { continue };
        let Some(namespace) = symbol.namespace.clone() else { continue };
        let kinds = function.params.iter().map(|parameter| match parameter.ty {
            Type::U8 | Type::S8 | Type::U16 | Type::S16 | Type::U32 | Type::S32 | Type::S64 => Some(true),
            Type::F32 | Type::F64 => Some(false),
            _ => None,
        }).collect::<Vec<_>>();
        if kinds.iter().any(Option::is_some) {
            hints.insert((namespace, symbol.name.clone()), kinds);
        }
    }
    hints
}

fn declared_namespace(forms: &[suss_reader::forms::Form]) -> Option<String> {
    use suss_reader::forms::Kind;
    let Kind::List(items) = &forms.first()?.kind else { return None };
    match (&items.first()?.kind, &items.get(1)?.kind) {
        (Kind::Symbol(head), Kind::Symbol(name)) if head.name == "ns" => Some(name.name.clone()),
        _ => None,
    }
}

fn prepare_inputs_with_hints(
    inputs: &[SourceInput],
    source_paths: &[PathBuf],
    command: bool,
    imports: &[Symbol],
    compile_fuel: Option<u64>,
    direct_linking: bool,
    param_hints: std::collections::BTreeMap<(String, String), Vec<Option<bool>>>,
    wit: Option<(&wit_parser::Resolve, wit_parser::WorldId)>,
    link: &LinkOptions,
) -> Result<Vec<PreparedFragment>, SessionError> {
    let _memory = portable::memory::operation().map_err(SessionError::Compile)?;
    let generated = match wit {
        Some((resolve, world)) => bindings::select(inputs, source_paths, imports, resolve, world)?,
        None => bindings::Bindings::default(),
    };
    let mut core = portable::bootstrap::shipped(Phase::Runtime)
        .map_err(SessionError::Compile)?
        .clone();
    core.environment
        .enter_namespace(Phase::Runtime, "user")
        .map_err(SessionError::Compile)?;
    if command {
        let exit = core
            .environment
            .declare_cell(Phase::Runtime, "wasi.cli", "exit-with-code")
            .map_err(SessionError::Compile)?;
        core.cells.push(exit);
    }
    for symbol in imports {
        if let Some(ns) = symbol.namespace.as_deref().filter(|ns| portable::stdlib::binding_library(ns, Phase::Runtime)) {
            return Err(SessionError::Compile(portable::Diagnostic {
                span: 0..0,
                message: format!("Generated WIT namespace {ns} conflicts with an import"),
            }));
        }
        let cell = core
            .environment
            .declare_cell(
                Phase::Runtime,
                symbol
                    .namespace
                    .as_deref()
                    .expect("validated qualified import"),
                &symbol.name,
            )
            .map_err(SessionError::Compile)?;
        core.environment.reserve_import_definition(cell.clone());
        core.cells.push(cell);
    }
    // AOT builds direct-link user code (#360); sessions and the REPL don't.
    let mut environment = core.environment.clone();
    environment.set_direct_linking(direct_linking);
    environment.aot_load = Some(if link.enabled() || link.tree_shake.is_some() {
        super::link::Emission::Deferred
    } else {
        super::link::Emission::Immediate
    });
    environment.report_load = command;
    environment.set_export_param_hints(param_hints);
    let mut snapshot = CompilationSnapshot::new(
        environment,
        Phase::Runtime,
        source_paths.to_vec(),
        BTreeSet::from([
            ModuleIdentity::new(Phase::Runtime, "suss.core").map_err(SessionError::Compile)?
        ]),
    );
    for symbol in imports {
        snapshot.provided.insert(
            ModuleIdentity::new(
                Phase::Runtime,
                symbol
                    .namespace
                    .as_deref()
                    .expect("validated qualified import"),
            )
            .map_err(SessionError::Compile)?,
        );
    }
    let mut macros = compilation_macros(compile_fuel)?;
    if command {
        snapshot.provided.insert(
            ModuleIdentity::new(Phase::Runtime, "wasi.cli").map_err(SessionError::Compile)?,
        );
    }
    let mut fragments = vec![core];
    // Only sources prepared during this batch suppress a later selected root.
    // Bootstrap provisioning does not mean an explicitly selected file ran.
    let mut prepared_sources = BTreeSet::new();
    for (index, source) in generated.modules.iter().chain(inputs).enumerate() {
        let identity = source
            .namespace
            .as_deref()
            .map(|namespace| {
                ModuleIdentity::new(Phase::Runtime, namespace).map_err(SessionError::Compile)
            })
            .transpose()?;
        if identity
            .as_ref()
            .is_some_and(|identity| prepared_sources.contains(identity))
        {
            continue;
        }
        let mut origin = portable::SourceOrigin::new(source.source.as_str(), source.path.clone());
        if let Some(namespace) = source.namespace.clone().or_else(|| declared_namespace(&source.forms)) {
            let named = portable::resolve::locate_source_if_present(&namespace, source_paths, 0..0);
            origin = if named.is_ok_and(|path| path.is_some() && path == source.path) {
                origin.located(&namespace)
            } else {
                origin.in_namespace(&namespace)
            };
        }
        let (prepared, completed) = prepare_script_compiled_batch(
            snapshot,
            &mut macros,
            source.forms.clone(),
            source.source.len(),
            &origin,
        )
        .map_err(|error| match error {
            SessionError::Compile(mut diagnostic) => {
                if let Some(path) = &source.path {
                    let at = origin
                        .position(diagnostic.span.start)
                        .map_or(String::new(), |at| format!(":{}:{}", at.line, at.column));
                    diagnostic.message = format!(
                        "While compiling {}{at}: {}",
                        path.display(), diagnostic.message
                    );
                }
                SessionError::Compile(diagnostic)
            }
            error => error,
        })?;
        snapshot = completed;
        if let Some(identity) = identity {
            snapshot.provided.insert(identity.clone());
            prepared_sources.insert(identity);
        }
        for input in prepared {
            let PreparedScript::Runtime(input, _) = input else {
                continue;
            };
            // All declarations are already staged by the common source pipeline.
            // Module artifacts retain their own immutable source/phase identities.
            for module in input.modules {
                if inputs.iter().any(|selected| {
                    selected.path.as_ref() == Some(&module.source_path)
                        && selected.source != module.source
                }) {
                    return Err(SessionError::Compile(portable::Diagnostic {
                        span: 0..0,
                        message: format!(
                            "Selected project source changed during compilation: {}",
                            module.source_path.display()
                        ),
                    }));
                }
                prepared_sources.insert(module.identity.clone());
                fragments.push(PreparedFragment {
                    wasm: module.wasm,
                    pending: module.pending,
                    environment: input.fragment.environment.clone(),
                    cells: input.fragment.cells.clone(),
                    namespace_directive: None,
                    definition: None, rest: Vec::new(),
                });
            }
            fragments.push(input.fragment);
        }
        if index + 1 == generated.modules.len() {
            // Seal the generated namespaces before preparing application code.
            // The first catalog with this marker supplies the schema environment.
            for library in &generated.modules {
                snapshot.environment.seal_wit_library(library.namespace.as_deref().unwrap());
            }
            snapshot.environment.wit.records = Some(generated.records.clone().into());
            fragments.last_mut().unwrap().environment.wit = snapshot.environment.wit.clone();
            snapshot.environment.enter_namespace(Phase::Runtime, "user").map_err(SessionError::Compile)?;
        }
    }
    retention::load(link, &mut snapshot, &mut macros, &mut fragments)?;
    // An explicit unpruned build exercises the same deferred input path.
    // Flush before mapping exports or constructing command adapters.
    if link.tree_shake == Some(false) {
        super::link::emit_units(&mut fragments, false).map_err(SessionError::Compile)?;
    }
    // Catalogs remain reusable by ordinary incremental preparation. Assembly
    // reads the sealed artifact markers, not a sticky catalog policy (#312).
    for fragment in &mut fragments {
        fragment.environment.aot_load = None;
        fragment.environment.report_load = false;
        fragment.environment.clear_import_definitions();
    }
    Ok(fragments)
}

// Configure the existing Macro Session once, before any selected-source preparation.
// This changes neither caller Runtime options nor the generated artifact's execution policy.
fn compilation_macros(compile_fuel: Option<u64>) -> Result<CompiledMacros, SessionError> {
    let mut macros = CompiledMacros::new()?;
    macros.print_to_stderr()?;
    macros.set_operation_fuel(compile_fuel.unwrap_or(portable::DEFAULT_COMPILE_FUEL));
    Ok(macros)
}

#[cfg(all(test, not(suss_generator)))]
mod compilation_budget_tests {
    use super::*;
    #[test]
    fn aot_compilation_options_preserve_default_and_explicit_zero() {
        assert_eq!(AotOptions::default().compile_fuel, None);
        let mut macros = compilation_macros(None).unwrap();
        assert_eq!(portable::ExpansionHost::expansion_work_fuel(&macros), portable::DEFAULT_COMPILE_FUEL);
        macros = compilation_macros(Some(0)).unwrap();
        assert_eq!(portable::ExpansionHost::expansion_work_fuel(&macros), 0);
        macros = compilation_macros(Some(10_000_000_000)).unwrap();
        assert_eq!(portable::ExpansionHost::expansion_work_fuel(&macros), 10_000_000_000);
    }
}
