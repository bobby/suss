//! Keep generated and imported boundary definitions out of user declarations.
use super::*;

#[derive(Debug, Clone, Default)]
pub(crate) struct WitBindings {
    pub(crate) records: Option<std::sync::Arc<BTreeMap<usize, String>>>,
    sealed: BTreeSet<String>,
}

impl Environment {
    /// Only on the private compilation snapshot for an embedded helper.
    pub(crate) fn begin_wit_library(&mut self, namespace: &str) {
        self.wit.sealed.remove(namespace);
    }

    pub(crate) fn seal_wit_library(&mut self, namespace: &str) {
        self.record_publication(|| publication::Change::SealWit(namespace.into()));
        self.wit.sealed.insert(namespace.into());
    }

    pub(crate) fn reserve_import_definition(&mut self, cell: Global) {
        self.import_definitions.insert(cell);
    }
    pub(crate) fn has_import(&self, namespace: &str, name: &str) -> bool {
        self.import_definitions.contains(&Global {
            phase: Phase::Runtime,
            namespace: namespace.into(),
            name: name.into(),
        })
    }
    pub(crate) fn clear_import_definitions(&mut self) {
        self.import_definitions = PersistentSet::default();
    }
    /// Adapters depend on the generated constructors and descriptors.
    /// A mutable Var would allow replacing them via alter-var-root.
    pub(crate) fn check_wit_binding(
        &self,
        cell: &Global,
        span: std::ops::Range<usize>,
    ) -> Result<(), Diagnostic> {
        if cell.phase() == Phase::Runtime && self.wit.sealed.contains(cell.namespace())
        {
            return Err(Diagnostic {
                span,
                message: format!(
                    "Cannot replace or take a Var for generated WIT binding {}/{}",
                    cell.namespace(),
                    cell.name()
                ),
            });
        }
        Ok(())
    }
    pub(crate) fn check_import_definition(&self, cell: &Global) -> Result<(), Diagnostic> {
        self.check_wit_binding(cell, 0..0)?;
        if self.import_definitions.contains(cell) {
            return Err(error("Async import cell must not have a source definition"));
        }
        Ok(())
    }
}
