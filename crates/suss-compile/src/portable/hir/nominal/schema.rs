//! Analyze nominal fields and descriptor schema.
use super::*;

impl Analyzer<'_> {
    // Pinned analyzer retains these three field flags; type hints do not impose
    // a runtime guard. Other field attributes remain outside this bounded port.
    pub(in crate::portable) fn field_mutable(field: &Form) -> Result<bool, Diagnostic> {
        let mut flags = [false; 3];
        for metadata in field.metadata.iter().rev() {
            let mut apply = |key: &Form, value: bool| -> Result<(), Diagnostic> {
                let Kind::Keyword(key) = &key.kind else {
                    return Err(fail(
                        metadata.span.clone(),
                        "Unsupported type field attribute",
                    ));
                };
                if key.namespace.is_some() {
                    return Err(fail(
                        metadata.span.clone(),
                        "Unsupported type field attribute",
                    ));
                }
                match key.name.as_str() {
                    "mutable" => flags[0] = value,
                    "unsynchronized-mutable" => flags[1] = value,
                    "volatile-mutable" => flags[2] = value,
                    // Compiled macros return indexing-reader metadata on field
                    // symbols. These source facts do not change mutability;
                    // keep them on the declaration for source analysis.
                    "tag" | "file" | "line" | "column" | "end-line" | "end-column" => {}
                    _ => {
                        return Err(fail(
                            metadata.span.clone(),
                            "Unsupported type field attribute",
                        ));
                    }
                }
                Ok(())
            };
            match &metadata.kind {
                Kind::Keyword(_) => apply(metadata, true)?,
                Kind::Symbol(_) | Kind::String(_) => {} // shorthand type tag
                Kind::Map(entries) => {
                    for entry in entries.chunks_exact(2) {
                        apply(
                            &entry[0],
                            !matches!(entry[1].kind, Kind::Nil | Kind::Bool(false)),
                        )?;
                    }
                }
                _ => {
                    return Err(fail(
                        metadata.span.clone(),
                        "Unsupported type field attribute",
                    ));
                }
            }
        }
        Ok(flags.into_iter().any(|flag| flag))
    }
    /// Field name literals, and the names of the `^:mutable` ones.
    pub(super) fn type_schema(&self, fields: &[Form]) -> Result<(Vec<Hir>, Vec<Hir>), Diagnostic> {
        let mut seen = BTreeSet::new();
        let mut schema = Vec::new();
        let mut mutable = Vec::new();
        for field in fields {
            let Kind::Symbol(symbol) = &field.kind else {
                return Err(fail(
                    field.span.clone(),
                    "Type fields require unqualified symbols",
                ));
            };
            // Pinned constructors assign this.__proto__, invoking the inherited
            // setter rather than creating a field. Physical protocol slots must
            // not silently turn that prototype mutation into an ordinary field.
            if symbol.name == "__proto__" {
                return Err(fail(
                    field.span.clone(),
                    "Type __proto__ fields require unsupported prototype mutation",
                ));
            }
            if symbol.namespace.is_some() || symbol.name == "&" || !seen.insert(symbol.name.clone())
            {
                return Err(fail(
                    field.span.clone(),
                    "Type field names must be unqualified and distinct",
                ));
            }
            let name = self.literal_form(field, Literal::String(crate::portable::compiler_names::munge_name(&symbol.name.encode_utf16().collect::<Vec<_>>())));
            if Self::field_mutable(field)? {
                mutable.push(name.clone());
            }
            schema.push(name);
        }
        Ok((schema, mutable))
    }
}
