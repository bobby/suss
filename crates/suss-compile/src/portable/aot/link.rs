//! Only the AOT driver can request deferred Runtime emission. Session and
//! public preparation APIs always deliver complete, sealed Wasm artifacts.
use super::{Diagnostic, Phase, PreparedFragment, artifact_identity, error};
use crate::portable::{SourceOrigin, compile_ir, initialization, ir, memory};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emission {
    Immediate,
    Deferred,
}

#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub function: ir::Function,
    pub origin: Option<SourceOrigin>,
    pub dependencies: Option<Vec<(String, String)>>,
}

pub(super) fn emit_sources(
    sources: &mut [PreparedFragment],
    roots: &ir::world::Roots,
) -> Result<(), Diagnostic> {
    let mut functions = sources
        .iter_mut()
        .filter_map(|source| source.pending.as_mut().map(|unit| &mut unit.function))
        .collect::<Vec<_>>();
    if functions.is_empty() {
        return Ok(());
    }
    ir::world::retain_sources(&mut functions, roots)?;
    for source in sources {
        let Some(unit) = source.pending.take() else {
            continue;
        };
        // Verify the rewritten SSA, then seal the actual load requirement
        // together with the original immutable source and macro graph.
        let bytes = initialization::mark(compile_ir(&unit.function)?);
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkOptions {
    pub tree_shake: Option<bool>,
    pub keep_vars: BTreeSet<String>,
    pub keep_namespaces: BTreeSet<String>,
}

fn canonical(ns: &str) -> &str {
    resolve::canonical(resolve::required(ns))
}

impl LinkOptions {
    pub fn enabled(&self) -> bool {
        self.tree_shake
            .unwrap_or(!self.keep_vars.is_empty() || !self.keep_namespaces.is_empty())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.tree_shake == Some(false)
            && (!self.keep_vars.is_empty() || !self.keep_namespaces.is_empty())
        {
            return Err("--no-tree-shake conflicts with --keep-var and --keep-ns".into());
        }
        for namespace in &self.keep_namespaces {
            resolve::valid_namespace(namespace)
                .map_err(|_| format!("Invalid --keep-ns {namespace:?}"))?;
        }
        for var in &self.keep_vars {
            let invalid =
                || format!("Invalid --keep-var {var:?}, expected a qualified Runtime Var");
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
