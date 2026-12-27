//! Capture one deterministic witness per publication. A witness uses the
//! original SSA offsets, before compaction. Never traverse hash-map order.
use super::*;
use serde_json::{Value as Json, json};

#[derive(Default)]
pub(crate) struct Trace {
    pub paths: Vec<Option<String>>,
    pub definitions: Vec<Json>,
    pub registrations: BTreeMap<String, BTreeMap<String, usize>>,
    pub explicit: BTreeSet<String>,
    pub exports: BTreeSet<String>,
    pub slots: BTreeMap<usize, String>,
}

impl Trace {
    pub(super) fn record(
        &mut self,
        functions: &[&mut Function],
        defs: &[Vec<Option<&Operation>>],
        parents: &HashMap<Node, Option<Node>>,
        roots: &Roots,
    ) {
        let mut labels = HashMap::new();
        let mut publications = Vec::new();
        for (unit, local) in defs.iter().enumerate() {
            for (index, op) in local.iter().enumerate() {
                let node = Node(unit, ValueId(index));
                if let Some(Operation::Nominal { operation, .. }) = op {
                    let kind = match operation {
                        N::NativeSet(_) => Some("native-method"),
                        N::NativeMarker(_) => Some("native-marker"),
                        N::Set => Some("protocol-method"),
                        N::ObjectSet => Some("object-method"),
                        N::InlineMarker | N::Marker => Some("marker"),
                        N::LiveDispatcher | N::IFnLiveDispatcher => Some("dispatcher"),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let decision = if parents.contains_key(&node) {
                            "retained"
                        } else {
                            "removed"
                        };
                        *self
                            .registrations
                            .entry(kind.into())
                            .or_default()
                            .entry(decision.into())
                            .or_default() += 1;
                    }
                }
                let (name, kind, root) = match op {
                    Some(Operation::Nominal {
                        operation: N::BindingRootSet | N::BindingRootDefine,
                        arguments,
                    }) => {
                        let Some(Operation::GlobalCell(g)) = local[arguments[0].0] else {
                            continue;
                        };
                        let name = g.import_name();
                        let root = roots.cells.contains(&name);
                        (name, "cell", root)
                    }
                    Some(Operation::GlobalWrite { global, .. }) => {
                        let name = global.import_name();
                        let root = roots.cells.contains(&name);
                        (name, "write", root)
                    }
                    Some(Operation::Nominal {
                        operation: N::DirectLinkDefine(link),
                        ..
                    }) => {
                        let (slot, revision) = crate::portable::hir::link_parts(*link);
                        let name = self
                            .slots
                            .get(&slot)
                            .cloned()
                            .unwrap_or_else(|| format!("slot.{slot}"));
                        (
                            name,
                            "direct",
                            roots.slots.contains(&slot) || roots.links.contains(&revision),
                        )
                    }
                    _ => continue,
                };
                labels.insert(node, (name, kind, root));
                publications.push(node);
            }
        }
        for node in publications {
            let mut at = node;
            let mut path = vec![];
            let reason = loop {
                let Node(unit, id) = at;
                let label = labels.get(&at);
                let parent = parents.get(&at);
                if label.is_some() || !matches!(parent, Some(Some(_))) {
                    let span = &functions[unit].values[id.0].span;
                    path.push(json!({"unit":unit, "source":self.paths.get(unit), "start":span.start,
                        "end":span.end, "value":id.0, "var":label.map(|l| &l.0), "kind":label.map(|l| l.1)}));
                }
                match parent {
                    Some(Some(previous)) => at = *previous,
                    None => break "removed",
                    Some(None) => {
                        break match label {
                            Some((name, _, true)) if self.explicit.contains(name) => "explicit",
                            Some((name, _, true)) if self.exports.contains(name) => "export",
                            Some((_, _, true)) => "module import",
                            _ => "initializer",
                        };
                    }
                }
            };
            path.reverse();
            self.definitions
                .push(json!({"var":labels[&node].0, "kind":labels[&node].1,
                "reason":reason, "path":path}));
        }
    }
}
