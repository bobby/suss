//! Only the AOT driver can request deferred Runtime emission. Session and
//! public preparation APIs always deliver complete, sealed Wasm artifacts.
use super::{Diagnostic, Phase, PreparedFragment, artifact_identity, error};
use crate::portable::{SourceOrigin, artifact_cache::ArtifactCache, initialization, ir, memory};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emission {
    Immediate,
    Deferred,
}

#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub slots: std::collections::BTreeMap<usize, String>,
    pub key: Option<[u8; 32]>,
    pub remaining: u64,
    pub forms: Vec<suss_reader::forms::Form>,
    pub hir: crate::portable::hir::Hir,
    pub function: ir::Function,
    pub origin: Option<SourceOrigin>,
    pub dependencies: Option<Vec<(String, String)>>,
}

impl Unit {
    pub(super) fn lower_again(
        &mut self,
        hir: &crate::portable::hir::Hir,
    ) -> Result<ir::Function, Diagnostic> {
        ir::lower_metered(hir, &mut |work| debit(&mut self.remaining, work, &hir.span))
    }
}

fn debit(remaining: &mut u64, work: u64, span: &std::ops::Range<usize>) -> Result<(), Diagnostic> {
    *remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
        span: span.clone(),
        message: "Artifact preparation fuel exhausted during AOT linking".into(),
    })?;
    Ok(())
}

pub(super) fn emit_sources(
    sources: &mut [PreparedFragment],
    roots: &ir::world::Roots,
    trace: Option<&mut ir::world::Trace>,
) -> Result<(), Diagnostic> {
    super::publication::select(sources, roots)?;
    let mut functions = sources
        .iter_mut()
        .filter_map(|source| source.pending.as_mut().map(|unit| &mut unit.function))
        .collect::<Vec<_>>();
    if functions.is_empty() {
        return Ok(());
    }
    ir::world::retain_sources(&mut functions, roots, trace)?;
    emit_units(sources, true)
}

pub(super) fn emit_units(
    sources: &mut [PreparedFragment],
    rewritten: bool,
) -> Result<(), Diagnostic> {
    let mut cache = ArtifactCache::default();
    for source in sources {
        let Some(mut unit) = source.pending.take() else {
            continue;
        };
        // Verify the rewritten SSA, then seal the actual load requirement
        // together with the original immutable source and macro graph.
        // Reuse a unit only after graph selection. The existing fragment
        // key includes the rewritten IR (including local link identities),
        // selected forms, source path and exact macro input fingerprints.
        // Unknown dependencies bypass the cache. Load markers and source
        // identities are sealed below on both fresh builds and cache hits.
        let bytes = initialization::mark(if rewritten {
            cache.emit_metered(
                &unit.function,
                Phase::Runtime,
                &unit.forms,
                unit.origin.as_ref(),
                unit.dependencies.as_deref(),
                &mut |work| debit(&mut unit.remaining, work, &unit.function.span),
            )?
        } else {
            cache.emit_prepared(&unit.function, unit.key)?
        });
        source.wasm = artifact_identity::annotate_source(
            &bytes,
            Phase::Runtime,
            unit.origin.as_ref(),
            unit.dependencies.as_deref(),
        )
        .map_err(error)?;
        memory::charge(
            memory::Stage::Artifacts,
            source.wasm.len(),
            unit.function.span.clone(),
        )?;
    }
    Ok(())
}

use crate::portable::resolve;
use std::collections::BTreeSet;

/// AOT selection shared by file, namespace, project and command builds.
/// Ordered sets ensure option order cannot affect initialization or cache keys.
#[derive(Clone, Debug, Default)]
pub struct LinkOptions {
    /// Collect per-link diagnostics. Shared by clones within one build.
    pub report: Option<LinkReport>,
    pub tree_shake: Option<bool>,
    pub keep_vars: BTreeSet<String>,
    pub keep_namespaces: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct LinkReport {
    pub queries: BTreeSet<String>,
    builds: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
}

impl LinkReport {
    pub fn take(&self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.builds.lock().unwrap())
    }

    pub(super) fn record(&self, mut trace: ir::world::Trace, fragments: &[PreparedFragment]) {
        let queries = self
            .queries
            .iter()
            .map(|q| {
                let (ns, name) = q.split_once('/').unwrap();
                format!("{}/{name}", canonical(ns))
            })
            .collect::<BTreeSet<_>>();
        if !queries.is_empty() {
            trace
                .definitions
                .retain(|d| d["var"].as_str().is_some_and(|v| queries.contains(v)));
        }
        let bytes: Vec<_> = fragments.iter().map(|f| f.wasm.len()).collect();
        self.builds.lock().unwrap().push(serde_json::json!({
            "exports":trace.exports, "queries":queries, "definitions":trace.definitions,
            "bootstrap_bytes":bytes[0], "source_bytes":&bytes[1..], "sources": trace.paths
        }));
    }
}

fn canonical(ns: &str) -> &str {
    resolve::canonical(resolve::required(ns))
}

impl LinkOptions {
    // Isolate the intermediate trace until assembly and validation succeed.
    // Cloned options can serve independent worlds concurrently.
    #[cfg(suss_host)]
    pub(super) fn for_assembly(&self) -> Self {
        let mut local = self.clone();
        if let Some(report) = &mut local.report {
            report.builds = Default::default();
        }
        local
    }

    #[cfg(suss_host)]
    pub(super) fn publish(&self, local: &Self, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        if let (Some(report), Some(trace)) = (&self.report, &local.report) {
            let contract = super::contract::inspect(&bytes).map_err(|e| e.to_string())?;
            let [mut build]: [_; 1] = trace
                .take()
                .try_into()
                .map_err(|_| "Expected one link trace per component")?;
            build["component"] = contract;
            report.builds.lock().unwrap().push(build);
        }
        Ok(bytes)
    }

    /// Explicit CLI disabling clears inherited roots. Otherwise flags add
    /// roots, and an explicit request to link overrides a disabled default.
    pub fn with_overrides(&self, flags: &Self) -> Self {
        if flags.tree_shake == Some(false) {
            return flags.clone();
        }
        let mut result = self.clone();
        if flags.enabled() {
            result.tree_shake = Some(true);
        }
        result.report = flags.report.clone();
        result.keep_vars.extend(flags.keep_vars.iter().cloned());
        result
            .keep_namespaces
            .extend(flags.keep_namespaces.iter().cloned());
        result
    }

    pub fn enabled(&self) -> bool {
        self.tree_shake.unwrap_or(
            self.report.is_some() || !self.keep_vars.is_empty() || !self.keep_namespaces.is_empty(),
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.tree_shake == Some(false)
            && (!self.keep_vars.is_empty() || !self.keep_namespaces.is_empty())
        {
            return Err("--no-tree-shake conflicts with --keep-var and --keep-ns".into());
        }
        if self.tree_shake == Some(false) && self.report.is_some() {
            return Err("--no-tree-shake conflicts with --link-report and --why-kept".into());
        }
        for namespace in &self.keep_namespaces {
            resolve::valid_namespace(namespace)
                .map_err(|_| format!("Invalid --keep-ns {namespace:?}"))?;
        }
        for var in self
            .keep_vars
            .iter()
            .chain(self.report.iter().flat_map(|r| &r.queries))
        {
            let invalid = || {
                format!(
                    "Invalid --keep-var or --why-kept {var:?}, expected a qualified Runtime Var"
                )
            };
            let (ns, name) = var.split_once('/').ok_or_else(invalid)?;
            resolve::valid_namespace(ns).map_err(|_| invalid())?;
            if name.is_empty()
                || (name != "/" && name.contains('/'))
                || name.chars().any(char::is_whitespace)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(crate) fn requested_namespaces(&self) -> BTreeSet<&str> {
        self.keep_namespaces
            .iter()
            .map(String::as_str)
            .chain(
                self.keep_vars
                    .iter()
                    .filter_map(|var| var.split_once('/').map(|(ns, _)| ns)),
            )
            .map(canonical)
            .collect()
    }

    pub(super) fn add_roots(
        &self,
        fragments: &[PreparedFragment],
        roots: &mut ir::world::Roots,
    ) -> Result<(), Diagnostic> {
        if self.keep_vars.is_empty() && self.keep_namespaces.is_empty() {
            return Ok(());
        }
        let namespaces: BTreeSet<_> = self
            .keep_namespaces
            .iter()
            .map(|ns| canonical(ns))
            .collect();
        let mut missing: BTreeSet<_> = self
            .keep_vars
            .iter()
            .filter_map(|var| var.split_once('/'))
            .map(|(ns, name)| (canonical(ns), name))
            .collect();
        for cell in fragments
            .iter()
            .flat_map(|f| &f.cells)
            .filter(|cell| cell.phase() == Phase::Runtime)
        {
            if missing.remove(&(cell.namespace(), cell.name()))
                || namespaces.contains(cell.namespace())
            {
                roots.cells.insert(cell.import_name());
            }
        }
        if let Some((ns, name)) = missing.first() {
            return Err(error(format!(
                "Unknown Runtime Var for --keep-var {ns}/{name}"
            )));
        }
        Ok(())
    }
}
