//! Whole-component Binaryen optimization of AOT builds (ADR-0005, #357).
//!
//! The component's runtime, bindings, fragment and adapter modules merge into
//! one module with `wasm-merge`, in instantiation order, so their start
//! functions run in the same order. Only the adapter's exports stay exported,
//! and `wasm-opt -O3` optimizes the result. Binaryen is a separately installed
//! tool: `wasm-opt` from `SUSS_WASM_OPT` or `PATH`, with `wasm-merge` beside it.
use super::Diagnostic;

#[cfg(suss_host)]
pub(crate) mod browser;
pub const BROWSER_OPTIMIZATION: &str = "suss.browser-optimization";
#[cfg(suss_host)]
use std::path::{Path, PathBuf};
#[cfg(suss_host)]
use std::process::Command;

/// The oldest Binaryen release whose output has been checked against Suss's
/// baseline and wasmtime 49.
#[cfg(suss_host)]
pub(crate) const MINIMUM_VERSION: u32 = 133;
/// Every proposal wasmtime 49 accepts. Newer ones stay off: Binaryen would
/// otherwise narrow exported types to exact references (custom descriptors)
/// or write imports in the compact encoding, which wasmtime 49 rejects.
#[cfg(suss_host)]
const FEATURES: &[&str] = &[
    "--all-features",
    "--disable-custom-descriptors",
    "--disable-compact-imports",
    "--disable-strings",
    "--disable-stack-switching",
    "--disable-shared-everything",
    "--disable-fp16",
    "--disable-multibyte",
    "--disable-custom-page-sizes",
    "--disable-wide-arithmetic",
    "--disable-acquire-release-atomics",
    "--disable-relaxed-atomics",
];
/// The adapter's exports, renamed so that merging can't rename them for a
/// conflict with another module's export.
#[cfg(suss_host)]
const PREFIX: &str = "suss.out.";

fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..0,
        message: message.into(),
    }
}

/// Optimization level passed to `wasm-opt` (#379).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptLevel {
    O2,
    #[default]
    O3,
    Os,
}

impl OptLevel {
    pub fn as_flag(self) -> &'static str {
        match self {
            Self::O2 => "-O2",
            Self::O3 => "-O3",
            Self::Os => "-Os",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim() {
            "O2" | "-O2" | "2" | "o2" => Ok(Self::O2),
            "O3" | "-O3" | "3" | "o3" | "release" => Ok(Self::O3),
            "Os" | "-Os" | "s" | "os" | "size" => Ok(Self::Os),
            other => Err(format!(
                "unknown optimization level {other:?}; expected O2, O3, or Os"
            )),
        }
    }
}

impl std::fmt::Display for OptLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::O2 => "O2",
            Self::O3 => "O3",
            Self::Os => "Os",
        })
    }
}

/// Binaryen optimization configuration shared across CLI subcommands and `deps.sus` (#379).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OptimizeConfig {
    pub level: OptLevel,
    pub closed_world: bool,
    /// Link the ordered application load separately from the browser runtime.
    pub merge_sources: bool,
}

impl OptimizeConfig {
    /// Cache key component capturing the installed Binaryen version,
    /// optimization level, and closed-world setting so upgrading Binaryen
    /// invalidates stale optimized artifacts (#379).
    #[cfg(suss_host)]
    pub fn cache_key(self) -> Result<String, String> {
        let version = binaryen_versions()?;
        Ok(format!(
            "binaryen-{version}-{}-cw{}{}",
            self.level,
            if self.closed_world { 1 } else { 0 },
            if self.merge_sources { "-sources" } else { "" }
        ))
    }
}

#[cfg(suss_host)]
struct Binaryen {
    opt: PathBuf,
    merge: PathBuf,
    versions: String,
}

#[cfg(suss_host)]
pub fn binaryen_versions() -> Result<String, String> {
    binaryen()
        .map(|tools| tools.versions)
        .map_err(|d| d.message)
}

#[cfg(suss_host)]
fn binaryen() -> Result<Binaryen, Diagnostic> {
    let opt = std::env::var_os("SUSS_WASM_OPT")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("wasm-opt"), PathBuf::from);
    let merge = match opt.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        Some(parent) => parent.join("wasm-merge"),
        None => PathBuf::from("wasm-merge"),
    };
    let versions = format!("{}-{}", check_version(&opt)?, check_version(&merge)?);
    Ok(Binaryen {
        opt,
        merge,
        versions,
    })
}

/// Use the optimizer's actual discovery path for the optional CLI health check.
#[cfg(suss_host)]
pub fn check_binaryen() -> Result<(), Diagnostic> {
    binaryen().map(|_| ())
}

#[cfg(suss_host)]
fn check_version(tool: &Path) -> Result<u32, Diagnostic> {
    let output = Command::new(tool).arg("--version").output().map_err(|failure| {
        error(format!(
            "--optimize needs Binaryen {MINIMUM_VERSION} or later: running {} failed ({failure}). \
             Install Binaryen, or set SUSS_WASM_OPT to its wasm-opt",
            tool.display()
        ))
    })?;
    if !output.status.success() {
        return Err(error(format!(
            "{} --version failed ({})",
            tool.display(),
            output.status
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text
        .split("version ")
        .nth(1)
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse::<u32>().ok())
        .ok_or_else(|| {
            error(format!(
                "Unrecognized {} version: {}",
                tool.display(),
                text.trim()
            ))
        })?;
    if version < MINIMUM_VERSION {
        return Err(error(format!(
            "--optimize needs Binaryen {MINIMUM_VERSION} or later; {} is version {version}",
            tool.display()
        )));
    }
    Ok(version)
}

/// A copy of `module` whose exports are `rename`'s answer for each export
/// name, dropping those it maps to None. Other sections are copied as they are.
pub(super) fn rewrite_exports(
    module: &[u8],
    rename: impl Fn(&str) -> Option<String>,
) -> Result<Vec<u8>, Diagnostic> {
    exports_with(module, wasm_encoder::ExportSection::new(), rename)
}

fn exports_with(
    module: &[u8],
    extra: wasm_encoder::ExportSection,
    rename: impl Fn(&str) -> Option<String>,
) -> Result<Vec<u8>, Diagnostic> {
    let mut extra = Some(extra);
    use wasmparser::{ExternalKind, Parser, Payload};
    let invalid =
        |failure: wasmparser::BinaryReaderError| error(format!("Invalid module: {failure}"));
    let mut output = module.get(..8).ok_or_else(|| error("Truncated module header"))?.to_vec();
    for payload in Parser::new(0).parse_all(module) {
        let payload = payload.map_err(invalid)?;
        let Some((id, range)) = payload.as_section() else {
            continue;
        };
        if let Payload::ExportSection(reader) = payload {
            let mut exports = extra.take().ok_or_else(|| error("Repeated export section"))?;
            for export in reader {
                let export = export.map_err(invalid)?;
                let Some(name) = rename(export.name) else {
                    continue;
                };
                let kind = match export.kind {
                    ExternalKind::Func => wasm_encoder::ExportKind::Func,
                    ExternalKind::Table => wasm_encoder::ExportKind::Table,
                    ExternalKind::Memory => wasm_encoder::ExportKind::Memory,
                    ExternalKind::Global => wasm_encoder::ExportKind::Global,
                    ExternalKind::Tag => wasm_encoder::ExportKind::Tag,
                    other => return Err(error(format!("Unsupported export kind {other:?}"))),
                };
                exports.export(&name, kind, export.index);
            }
            wasm_encoder::Section::append_to(&exports, &mut output);
        } else {
            if matches!(payload, Payload::StartSection { .. } | Payload::ElementSection(_)
                | Payload::DataCountSection { .. } | Payload::CodeSectionStart { .. } | Payload::DataSection(_))
                && let Some(pins) = extra.take() && !pins.is_empty()
            {
                wasm_encoder::Section::append_to(&pins, &mut output);
            }
            let range = range.start as usize..range.end as usize;
            output.push(id);
            wasm_encoder::Encode::encode(&(range.len() as u32), &mut output);
            // CodeSectionStart is reported before the parser has read
            // the bodies. A tool may have truncated the output mid-body.
            output.extend_from_slice(module.get(range).ok_or_else(|| error("Truncated module section"))?);
        }
    }
    if let Some(pins) = extra && !pins.is_empty() {
        wasm_encoder::Section::append_to(&pins, &mut output);
    }
    Ok(output)
}

/// A copy of `module` whose imports take `rename`'s module name where it
/// gives one. Other sections are copied as they are.
#[cfg(suss_host)]
pub(crate) fn rename_import_modules(
    module: &[u8],
    rename: impl Fn(&str) -> Option<String>,
) -> Result<Vec<u8>, Diagnostic> {
    use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
    use wasmparser::{Parser, Payload};
    let invalid =
        |failure: wasmparser::BinaryReaderError| error(format!("Invalid module: {failure}"));
    let mut output = module.get(..8).ok_or_else(|| error("Truncated module header"))?.to_vec();
    for payload in Parser::new(0).parse_all(module) {
        let payload = payload.map_err(invalid)?;
        let Some((id, range)) = payload.as_section() else {
            continue;
        };
        if let Payload::ImportSection(reader) = payload {
            let mut imports = wasm_encoder::ImportSection::new();
            for import in reader.into_imports() {
                let import = import.map_err(invalid)?;
                let ty = RoundtripReencoder
                    .entity_type(import.ty)
                    .map_err(|failure| error(format!("Invalid import: {failure}")))?;
                let module = rename(import.module).unwrap_or_else(|| import.module.to_owned());
                imports.import(&module, import.name, ty);
            }
            wasm_encoder::Section::append_to(&imports, &mut output);
        } else {
            let range = range.start as usize..range.end as usize;
            output.push(id);
            wasm_encoder::Encode::encode(&(range.len() as u32), &mut output);
            // CodeSectionStart is reported before the parser has read
            // the bodies. A tool may have truncated the output mid-body.
            output.extend_from_slice(module.get(range).ok_or_else(|| error("Truncated module section"))?);
        }
    }
    Ok(output)
}

#[cfg(suss_host)]
fn run(command: &mut Command, tool: &Path) -> Result<(), Diagnostic> {
    let output = command
        .output()
        .map_err(|failure| error(format!("Running {} failed: {failure}", tool.display())))?;
    if !output.status.success() {
        return Err(error(format!(
            "{} failed ({}): {}",
            tool.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// Merge `modules`, named as their importers name them and in instantiation
/// order, the last being the adapter, and optimize the result. The merged
/// module exports what the adapter exported, and imports only what no module
/// in the list provides.
#[cfg(suss_host)]
pub(crate) fn merge_with(
    modules: &[(String, Vec<u8>)],
    config: OptimizeConfig,
) -> Result<Vec<u8>, Diagnostic> {
    let binaryen = binaryen()?;
    let scratch =
        tempfile::tempdir().map_err(|e| error(format!("Creating Binaryen directory: {e}")))?;
    if config.merge_sources {
        return Err(error("--merge-sources requires an imported or async browser world"));
    }
    let directory = scratch.path();
    let exported = merge_modules(directory, &binaryen.merge, modules)?;
    optimize_module(directory, &binaryen.opt, &exported, config)
}

/// The last module owns the public interface of this group. Callers may
/// optimize it immediately or as part of an open browser component.
#[cfg(suss_host)]
fn merge_modules(
    directory: &Path,
    tool: &Path,
    modules: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, Diagnostic> {
    let write = |name: &str, bytes: &[u8]| {
        let path = directory.join(name);
        std::fs::write(&path, bytes)
            .map_err(|failure| error(format!("Writing {}: {failure}", path.display())))?;
        Ok::<_, Diagnostic>(path)
    };
    let mut merge = Command::new(tool);
    merge.args(FEATURES).arg("--rename-export-conflicts");
    let last = modules.len() - 1;
    for (index, (name, bytes)) in modules.iter().enumerate() {
        let bytes = if index == last {
            rewrite_exports(bytes, |export| Some(format!("{PREFIX}{export}")))?
        } else {
            bytes.clone()
        };
        merge
            .arg(write(&format!("module{index}.wasm"), &bytes)?)
            .arg(name);
    }
    let merged = directory.join("merged.wasm");
    run(merge.arg("-o").arg(&merged), tool)?;
    let merged = std::fs::read(&merged)
        .map_err(|failure| error(format!("Reading merged module: {failure}")))?;
    if !wasmparser::Parser::is_core_wasm(&merged) {
        return Err(error("Binaryen did not return a core module"));
    }
    rewrite_exports(&merged, |export| {
        export.strip_prefix(PREFIX).map(str::to_owned)
    })
}

#[cfg(suss_host)]
fn optimize_module(
    directory: &Path,
    tool: &Path,
    bytes: &[u8],
    config: OptimizeConfig,
) -> Result<Vec<u8>, Diagnostic> {
    let input = directory.join("input.wasm");
    let output = directory.join("output.wasm");
    std::fs::write(&input, bytes).map_err(|e| error(format!("Writing module: {e}")))?;
    // This directory is reused across modules. A tool that exits without
    // writing output must never return a previous module.
    if output.exists() {
        std::fs::remove_file(&output).map_err(|e| error(format!("Clearing optimized module: {e}")))?;
    }
    let mut cmd = Command::new(tool);
    cmd.args(FEATURES);
    if config.closed_world {
        cmd.args(["--closed-world", "--type-ssa", "--gufa", "--type-refining"]);
    }
    run(
        cmd.arg(config.level.as_flag())
            .arg(input)
            .arg("-o")
            .arg(&output),
        tool,
    )?;
    std::fs::read(output).map_err(|e| error(format!("Reading optimized module: {e}")))
}

/// Optimize the top-level core modules of an existing component. Nested
/// components retain their original bytes and own their internal modules.
#[cfg(suss_host)]
pub fn optimize_component(component: &[u8], config: OptimizeConfig) -> Result<Vec<u8>, String> {
    optimize_sections(component, config, false)
}

#[cfg(suss_host)]
fn optimize_sections(component: &[u8], config: OptimizeConfig, browser: bool) -> Result<Vec<u8>, String> {
    use wasm_encoder::Section;
    use wasmparser::{Parser, Payload};

    if config.merge_sources && !browser {
        return Err("--merge-sources requires browser compilation".into());
    }
    if config.closed_world {
        return Err(
            "--closed-world requires merged modules, use `suss compile --closed-world`".into(),
        );
    }
    if !Parser::is_component(component) {
        return Err("Expected a WebAssembly component".into());
    }
    let binaryen = binaryen().map_err(|d| d.message)?;
    let directory = tempfile::tempdir().map_err(|e| format!("Creating Binaryen directory: {e}"))?;
    let mut output = component[..8].to_vec();
    let mut depth = 0usize;
    for payload in Parser::new(0).parse_all(component) {
        let payload = payload.map_err(|e| format!("Invalid component: {e}"))?;
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                // The parser exposes an unchecked range before parsing a nested module.
                let raw = component
                    .get(range.start as usize..range.end as usize)
                    .ok_or("Truncated component section")?;
                let optimized;
                let data = if matches!(payload, Payload::ModuleSection { .. }) {
                    let run = |bytes: &[u8]| optimize_module(directory.path(), &binaryen.opt, bytes, config)
                        .map_err(|d| d.message);
                    optimized = if browser { browser::transform(raw, run)? } else { run(raw)? };
                    optimized.as_slice()
                } else {
                    raw
                };
                wasm_encoder::RawSection { id, data }.append_to(&mut output);
            }
        }
        match payload {
            Payload::ComponentSection { .. } | Payload::ModuleSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    Ok(output)
}
