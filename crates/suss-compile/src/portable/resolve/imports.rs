//! Keep generated and imported boundary definitions out of user declarations.
use super::*;

impl Environment {
    pub(crate) fn reserve_import_definition(&mut self, cell: Global) {
        self.import_definitions.insert(cell);
    }
    pub(crate) fn clear_import_definitions(&mut self) {
        self.import_definitions = PersistentSet::default();
    }
    pub(crate) fn check_import_definition(&self, cell: &Global) -> Result<(), Diagnostic> {
        if self.import_definitions.contains(cell) {
            if matches!(cell.namespace(), "suss.result" | "suss.wit.v2") {
                return Err(error("Cannot redefine a generated WIT binding"));
            }
            return Err(error("Async import cell must not have a source definition"));
        }
        Ok(())
    }
}
