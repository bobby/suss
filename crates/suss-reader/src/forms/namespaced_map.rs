//! Namespaced maps: `#:ns{…}`, `#::{…}` and `#::alias{…}`.
use super::*;

/// Marks the namespace of a symbol key that the compiler resolves, as it does
/// `Kind::AutoKeyword`. No symbol in source text can have such a namespace.
const AUTO: &str = "::";
/// The alias of a symbol key from `#::alias{…}`, or an empty one from `#::{…}`.
pub fn auto_symbol_alias(symbol: &Symbol) -> Option<&str> {
    symbol.namespace.as_deref()?.strip_prefix(AUTO)
}

/// Whether an entry of the map is known only once conditionals are selected.
fn unselected(items: &[Form], meter: &mut WorkMeter<'_>) -> Result<bool, ParseError> {
    for item in items {
        if pending_prefix(&item.kind, meter, item.span.clone())? { return Ok(true); }
    }
    Ok(false)
}
/// Whether this is a namespaced map with such an entry.
pub(super) fn awaits_selection(kind: &Kind) -> bool {
    matches!(kind, Kind::Tagged { tag, .. } if MapNamespace::of(tag).is_some())
}

pub(super) enum MapNamespace {
    Named(String),
    Auto(Option<String>),
}
impl MapNamespace {
    // A tag that source text cannot contain carries the namespace of a map
    // whose entries are not selected yet.
    fn tag(&self) -> Symbol {
        let name = match self {
            Self::Named(name) => format!(": {name}"),
            Self::Auto(alias) => format!(":: {}", alias.as_deref().unwrap_or("")),
        };
        Symbol { namespace: Some("suss".into()), name }
    }
    pub(super) fn of(tag: &Symbol) -> Option<Self> {
        if tag.namespace.as_deref() != Some("suss") { return None; }
        let (kind, name) = tag.name.split_once(' ')?;
        Some(match kind {
            ":" => Self::Named(name.into()),
            _ => Self::Auto((!name.is_empty()).then(|| name.into())),
        })
    }
    pub(super) fn qualify(&self, items: &mut [Form], meter: &mut WorkMeter<'_>) -> Result<(), ParseError> {
        let length = match self { Self::Named(name) | Self::Auto(Some(name)) => name.len(), Self::Auto(None) => 0 };
        for entry in items.chunks_exact_mut(2) {
            let key = &mut entry[0];
            // Repeating a long namespace over many keys can grow the input.
            charge(meter, length as u64 + 1, key.span.clone())?;
            match &mut key.kind {
                Kind::Keyword(keyword) => match (keyword.namespace.as_deref(), self) {
                    (Some("_"), _) => keyword.namespace = None,
                    (Some(_), _) => {}
                    (None, Self::Named(name)) => keyword.namespace = Some(name.clone()),
                    (None, Self::Auto(alias)) => {
                        let name = std::mem::take(&mut keyword.name);
                        key.kind = Kind::AutoKeyword(Keyword { namespace: alias.clone(), name });
                    }
                },
                Kind::Symbol(symbol) => {
                    symbol.namespace = match (symbol.namespace.as_deref(), self) {
                        (Some("_"), _) => None,
                        (Some(_), _) => continue,
                        (None, Self::Named(name)) => Some(name.clone()),
                        (None, Self::Auto(alias)) => Some(format!("{AUTO}{}", alias.as_deref().unwrap_or(""))),
                    };
                    // As in Clojure, a renamed symbol loses its metadata.
                    key.metadata.clear();
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Reader<'_, '_, '_> {
    /// Read the rest of a namespaced map, after `#:`.
    pub(super) fn namespaced_map(&mut self, start: usize) -> Result<Kind, ParseError> {
        // As for a tag, positions inside come from the eager reader.
        if let Some(capture) = &mut self.capture { capture.unsupported(); }
        let auto = self.peek() == Some(':');
        if auto { self.take(); }
        let name = self.token().to_owned();
        let named = valid_symbol(&name) && !numeric_start(&name) && !name.contains('/') && !matches!(name.as_str(), "nil" | "true" | "false");
        if !named && !(auto && name.is_empty()) {
            return Err(self.fail(start, "Namespaced map must specify a valid namespace"));
        }
        // Space may come before the map, but not a comment.
        while self.peek().is_some_and(|c| c.is_whitespace() || c == ',') { self.take(); }
        let map = self.offset;
        if self.peek().is_none() {
            return Err(self.incomplete(start, "Namespaced map must specify a map"));
        }
        if self.take() != Some('{') {
            return Err(self.fail(start, "Namespaced map must specify a map"));
        }
        let mut items = self.items(start, '}')?;
        let namespace = if auto { MapNamespace::Auto((!name.is_empty()).then_some(name)) } else { MapNamespace::Named(name) };
        if unselected(&items, self.meter)? {
            let form = Form { span: map..self.offset, metadata: Vec::new(), kind: Kind::Map(items) };
            return Ok(Kind::Tagged { tag: namespace.tag(), form: Box::new(form) });
        }
        if items.len() % 2 != 0 {
            return Err(self.fail(start, "Map requires an even number of forms"));
        }
        namespace.qualify(&mut items, self.meter)?;
        Ok(Kind::Map(items))
    }
}
