//! Keep generated and imported boundary definitions out of user declarations.
use super::*;

impl Environment {
    pub(crate) fn reserve_import_definition(&mut self, cell: Global) {
        self.import_definitions.insert(cell);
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
        if self.wit_records.is_some()
            && cell.phase() == Phase::Runtime
            && matches!(cell.namespace(), "suss.result" | "suss.wit.v2")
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
