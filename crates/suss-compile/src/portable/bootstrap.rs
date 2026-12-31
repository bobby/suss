//! Versioned portable bootstrap artifacts. Source analysis restores compiler facts;
//! guest initializers execute from shipped Wasm, never from a host evaluator.
use super::{
    Diagnostic, PreparedFragment,
    resolve::{Environment, Phase},
};
use crate::runtime_abi;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// 2: canonical EDN manifests (#299); 1 was JSON.
pub const FORMAT_VERSION: u32 = 2;
pub const SOURCE: &str = include_str!("../../../../runtime/core-import/suss/core.sus");
const DEPENDENCIES: &[u8] = include_bytes!("../../../../runtime/core-import/manifest.json");
const TARGET: &str = "portable-wasm-gc-shared-abi";
const MAX_ARTIFACT_BYTES: usize = 32 * 1024 * 1024;
// The artifacts are generated at build time by this same compiler, built as
// suss-compile-generator, into OUT_DIR (#383). The generator itself embeds
// none: it only generates.
#[cfg(not(suss_generator))]
const RUNTIME_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime.wasm"));
#[cfg(not(suss_generator))]
const RUNTIME_EDN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime.edn"));
#[cfg(not(suss_generator))]
const MACRO_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/macro.wasm"));
#[cfg(not(suss_generator))]
const MACRO_EDN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/macro.edn"));
#[cfg(suss_generator)]
const RUNTIME_WASM: &[u8] = &[];
#[cfg(suss_generator)]
const RUNTIME_EDN: &[u8] = &[];
#[cfg(suss_generator)]
const MACRO_WASM: &[u8] = &[];
#[cfg(suss_generator)]
const MACRO_EDN: &[u8] = &[];

/// Digest of the embedded inputs that `SUSS_COMPILER_SOURCE_SHA256` cannot
/// cover: core source, its import manifest and the versioned bootstrap
/// artifacts (which themselves record the compiler digest), plus the
/// compatibility lazy-seq, delay and vswap! sources. Regenerating core changes this without any
/// Rust change, so persistent caches must key on it too (#272).
pub fn embedded_sha256() -> &'static str {
    static DIGEST: OnceLock<String> = OnceLock::new();
    DIGEST.get_or_init(|| {
        let mut hash = Sha256::new();
        for part in [
            SOURCE.as_bytes(),
            DEPENDENCIES,
            RUNTIME_WASM,
            RUNTIME_EDN,
            MACRO_WASM,
            MACRO_EDN,
            crate::portable_lazy_seq::SOURCE.as_bytes(),
            crate::portable_state_macros::DELAY.as_bytes(),
            crate::portable_state_macros::VSWAP.as_bytes(),
            crate::portable_state_macros::WITH_PRECISION.as_bytes(),
            crate::portable_state_macros::CASE.as_bytes(),
        ] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        format!("{:x}", hash.finalize())
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Manifest {
    pub format_version: u32,
    pub phase: String,
    pub source_sha256: String,
    pub compiler_source_sha256: String,
    pub dependency_graph_sha256: String,
    pub runtime_abi: u32,
    pub compiler: String,
    pub wasm_tools: String,
    pub target: String,
    /// The bounded bootstrap currently has no configurable compiler options.
    pub flags: Vec<String>,
    pub wasm_sha256: String,
    pub cells: Vec<String>,
}
fn error(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        span: 0..SOURCE.len(),
        message: message.into(),
    }
}
/// Shipped core helpers private to `suss.core` (design decision 2026-10-25):
/// the upstream `defn-` helpers that take, return or edit collection storage
/// or nodes, plus core's shared string hash cache. Other upstream `defn-`
/// helpers (printing, comparison, reduction drivers) stay reachable because
/// core macro expansions refer to them from user code, as in ClojureScript;
/// direct linking already keeps their internal arguments out of user hands.
const CORE_PRIVATE: &[&str] = &[
    "var-watches", "runnable", "*transaction*", "*pending-sends*", "task-error", "capture-task",
    "enqueue", "run-next", "wait-for", "valid-state", "notify-change", "check-transaction",
    "flush-sends", "schedule-agent", "mutable-meta?", "matcher-find",
    "instant-january", "instant-month-days", "instant-text",
    "pattern-from-source",
    "instant-from-ms", "instant-read", "reader-instant", "reader-instant-tag?",
    "uuid-text", "uuid-hash-code", "uuid-from-parts", "uuid-read", "reader-uuid", "reader-uuid-tag?",
    "case-hash-code", "case-string-hash-code", "case-symbol-hash-code",
    "array-for", "unchecked-array-for", "unchecked-editable-array-for", "first-array-for-longvec",
    "pv-fresh-node", "pv-aget", "pv-aset", "pv-clone-node", "new-path", "push-tail", "pop-tail", "do-assoc",
    "tv-ensure-editable", "tv-editable-root", "tv-editable-tail", "tv-push-tail", "tv-pop-tail",
    "clone-and-set", "edit-and-set", "remove-pair", "create-node", "create-inode-seq", "create-array-node-seq",
    "inode-kv-reduce", "pack-array-node", "hash-collision-node-find-index", "bitmap-indexed-node-index",
    "balance-left", "balance-left-del", "balance-right", "balance-right-del", "tree-map-add", "tree-map-append",
    "tree-map-remove", "tree-map-replace", "tree-map-kv-reduce", "tree-map-seq-push", "create-tree-map-seq",
];
pub(crate) fn is_core_private(name: &str) -> bool {
    CORE_PRIVATE.contains(&name)
}
pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Runtime => "runtime",
        Phase::Macro => "macro",
    }
}
fn manifest(phase: Phase, wasm: &[u8], cells: &[super::resolve::Global]) -> Manifest {
    let abi = runtime_abi::Manifest::default();
    Manifest {
        format_version: FORMAT_VERSION,
        phase: phase_name(phase).into(),
        source_sha256: sha256(SOURCE.as_bytes()),
        compiler_source_sha256: env!("SUSS_COMPILER_SOURCE_SHA256").into(),
        dependency_graph_sha256: sha256(DEPENDENCIES),
        runtime_abi: abi.runtime_abi,
        compiler: abi.compiler,
        wasm_tools: abi.wasm_tools,
        target: TARGET.into(),
        flags: Vec::new(),
        wasm_sha256: sha256(wasm),
        cells: cells
            .iter()
            .map(|cell| format!("{}:{}", cell.import_module(), cell.import_name()))
            .collect(),
    }
}
fn catalog(phase: Phase) -> Result<super::AnalyzedFragment, Diagnostic> {
    let forms = suss_reader::forms::read_forms(SOURCE)
        .and_then(suss_reader::forms::resolve_conditionals)
        .map_err(|failure| Diagnostic {
            span: failure.span,
            message: failure.message,
        })?;
    let mut environment = Environment::default();
    environment.set_core_image_links(true);
    super::analyze_selected_fragment(
        forms,
        0..SOURCE.len(),
        &environment,
        phase,
        &mut super::NoExpansion,
        Some(&super::SourceOrigin::privileged(SOURCE)),
    )
}
/// The shipped core source.
pub fn core_source() -> &'static str {
    SOURCE
}
/// Analyze `source` as the shipped core is analyzed, recording its forms for
/// tooling (#299): privileged, with no macro expansion and no execution.
pub fn analyze_core_source(
    source: &str,
    phase: Phase,
) -> Result<Vec<super::analysis_record::RecordedFragment>, Diagnostic> {
    let forms = suss_reader::forms::read_forms(source)
        .and_then(suss_reader::forms::resolve_conditionals)
        .map_err(|failure| Diagnostic { span: failure.span, message: failure.message })?;
    let (result, fragments) = super::analysis_record::record(Box::new(|_| true), || {
        super::analyze_selected_fragment(
            forms,
            0..source.len(),
            &Environment::default(),
            phase,
            &mut super::NoExpansion,
            Some(&super::SourceOrigin::privileged(source)),
        )
    });
    result.map(|_| fragments)
}
/// Development generator; it does not execute source or invoke Java/Node.
pub fn generate(phase: Phase) -> Result<(Vec<u8>, Manifest), Diagnostic> {
    let analyzed = catalog(phase)?;
    let ir = super::ir::lower(&analyzed.hir)?;
    let wasm = identify_image(phase, &super::compile_ir(&ir)?)?;
    let manifest = manifest(phase, &wasm, &analyzed.cells);
    Ok((wasm, manifest))
}

/// A private lowering of the same catalog used to verify the shipped image.
/// Never mutate the shared bootstrap or run its initializers at compile time.
pub(super) fn runtime_ir() -> Result<super::ir::Function, Diagnostic> {
    super::analysis_record::internal_setup(|| {
        let analyzed = catalog(Phase::Runtime)?;
        super::ir::lower(&analyzed.hir)
    })
}

pub(super) fn identify_image(phase: Phase, wasm: &[u8]) -> Result<Vec<u8>, Diagnostic> {
    let dependencies = vec![("core-import-manifest".into(), sha256(DEPENDENCIES))];
    let wasm = super::artifact_identity::annotate_source(
        wasm, phase, Some(&super::SourceOrigin::new(SOURCE, None)), Some(&dependencies),
    ).map_err(error)?;
    Ok(wasm)
}
/// A manifest as its canonical EDN, as the artifacts record it.
pub fn manifest_edn(manifest: &Manifest) -> Result<String, String> {
    suss_reader::edn::to_string_pretty(manifest).map_err(|error| error.to_string())
}
/// Validate all identity inputs before a host can install or initialize the artifact.
/// Wasm validation/linking remains mandatory in the consuming host.
pub fn restore(phase: Phase, wasm: &[u8], edn: &[u8]) -> Result<PreparedFragment, Diagnostic> {
    restore_checked(phase, wasm, edn).map(|(fragment, _)| fragment)
}
fn restore_checked(phase: Phase, wasm: &[u8], edn: &[u8]) -> Result<(PreparedFragment, super::artifact_identity::Manifest), Diagnostic> {
    if wasm.len() > MAX_ARTIFACT_BYTES || edn.len() > 1024 * 1024 {
        return Err(error("Bootstrap artifact exceeds bounded size"));
    }
    let found: Manifest = std::str::from_utf8(edn)
        .map_err(|failure| failure.to_string())
        .and_then(|text| suss_reader::edn::from_str(text).map_err(|failure| failure.to_string()))
        .map_err(|failure| error(format!("Invalid bootstrap manifest: {failure}")))?;
    let mut expected = manifest(phase, wasm, &[]);
    expected.cells = found.cells.clone();
    if found != expected {
        return Err(error(
            "Bootstrap manifest identity mismatch; regenerate the versioned artifacts",
        ));
    }
    let analyzed = catalog(phase)?;
    let expected_cells = manifest(phase, wasm, &analyzed.cells).cells;
    if found.cells != expected_cells {
        return Err(error("Bootstrap binding catalog mismatch"));
    }
    runtime_abi::verify_artifact(wasm, &runtime_abi::Manifest::default()).map_err(error)?;
    let dependencies = vec![("core-import-manifest".into(), sha256(DEPENDENCIES))];
    let identity = super::artifact_identity::verify(wasm, super::artifact_identity::Expected {
        phase: Some(phase), source: Some(SOURCE), macro_dependencies: Some(&dependencies),
    }).map_err(error)?;
    wasmparser::Validator::new()
        .validate_all(wasm)
        .map_err(|failure| error(format!("Invalid bootstrap Wasm: {failure}")))?;
    Ok((PreparedFragment {
        wasm: wasm.to_vec(),
        pending: None,
        environment: analyzed.environment,
        cells: analyzed.cells,
        namespace_directive: analyzed.namespace_directive,
        definition: None, rest: Vec::new(),
    }, identity))
}
/// Cache immutable compiler facts and bytes, never guest roots or initialized state.
/// Every Session installs and executes these artifacts in its own Store.
pub fn shipped(phase: Phase) -> Result<&'static PreparedFragment, Diagnostic> {
    shipped_bundle(phase).map(|bundle| &bundle.fragment)
}

struct ShippedBootstrap {
    fragment: PreparedFragment,
}
fn shipped_bundle(phase: Phase) -> Result<&'static ShippedBootstrap, Diagnostic> {
    static RUNTIME: OnceLock<Result<ShippedBootstrap, String>> = OnceLock::new();
    static MACRO: OnceLock<Result<ShippedBootstrap, String>> = OnceLock::new();
    let (cache, wasm, edn): (_, &[u8], &[u8]) = match phase {
        Phase::Runtime => (&RUNTIME, RUNTIME_WASM, RUNTIME_EDN),
        Phase::Macro => (&MACRO, MACRO_WASM, MACRO_EDN),
    };
    cache
        .get_or_init(|| restore(phase, wasm, edn).map(|fragment| ShippedBootstrap { fragment })
            .map_err(|failure| failure.message))
        .as_ref()
        .map_err(|message| error(message.clone()))
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    /// Core's analysis keeps each namespace's identities in step with its
    /// bindings (#319).
    #[test]
    fn catalog_identities_match_bindings() {
        for phase in [super::Phase::Runtime, super::Phase::Macro] {
            super::catalog(phase).unwrap().environment.check_identities();
        }
    }

    /// Identities follow each kind of binding change: a compiler-owned cell
    /// replacing a source one, a reader cell promoted by `def`, and a rollback.
    #[test]
    fn identities_follow_binding_changes() {
        let phase = super::Phase::Runtime;
        let mut environment = super::Environment::new("user").unwrap();
        let protocol = environment.declare_cell(phase, "user", "P").unwrap();
        let key = environment.clone().protocol_key(&protocol, "m", 1);
        environment.declare_cell(phase, key.namespace(), key.name()).unwrap();
        environment.check_identities();
        environment.protocol_key(&protocol, "m", 1);
        environment.check_identities();
        environment.reader_sequence_cells(phase);
        environment.check_identities();
        environment.declare_cell(phase, "suss.core", "sequence").unwrap();
        environment.check_identities();
        let before = environment.clone();
        let added = environment.declare_cell(phase, "user", "x").unwrap();
        environment.check_identities();
        environment.restore_declarations(&before, &[added], phase);
        environment.check_identities();
        assert!(environment.source_namespace(phase, "user").unwrap().identities.iter().eq([&protocol]));
    }
}
