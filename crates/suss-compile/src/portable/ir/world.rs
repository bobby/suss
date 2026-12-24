//! Reachability of the trusted Runtime image, after lowering. Only the
//! initializer is sliced. A reachable closure retains every method, branch,
//! nested closure and continuation, including targets of indirect calls.
use super::*;
use crate::portable::hir::Nominal as N;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Roots {
    pub cells: BTreeSet<String>,
    pub slots: BTreeSet<usize>,
    pub links: BTreeSet<usize>,
}

// Each SSA result also names the action that produced it. Source dependencies
// go backwards. Publishing a root or installing a method adds the reverse
// edge from the thing being initialized to its initializer.
#[derive(Default)]
struct Graph {
    cells: BTreeMap<Global, Vec<ValueId>>,
    slots: BTreeMap<usize, Vec<ValueId>>,
    installs: HashMap<ValueId, Vec<ValueId>>,
    work: Vec<ValueId>,
}

impl Graph {
    fn index(&mut self, f: &Function, defs: &[Option<&Operation>], roots: &Roots) {
        use Operation::*;
        for block in &f.blocks {
            match &block.terminator {
                Terminator::Jump { arguments, .. } => self.work.extend(arguments),
                Terminator::Branch { condition, .. } => self.work.push(*condition),
                Terminator::Throw(v) | Terminator::Return(v) => self.work.push(*v),
            }
        }
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            let id = inst.result;
            match &inst.operation {
                Literal(_) | MakeClosure { .. } | MakeGeneralClosure { .. } | GlobalCell(_) => {}
                // The descriptor and class are private allocations. A method
                // installation can be dropped only with its fresh owner.
                // Extensions through a cell or a computed receiver are roots.
                Nominal {
                    operation:
                        N::CoreDescriptor
                        | N::CoreStaticsDescriptor
                        | N::CoreConstructibleDescriptor
                        | N::CoreClosedDescriptor
                        | N::Class,
                    ..
                } => {}
                Nominal {
                    operation: N::InlineMarker | N::Set | N::ObjectSet,
                    arguments,
                } if matches!(
                    defs[arguments[0].0],
                    Some(Nominal {
                        operation: N::Class,
                        ..
                    })
                ) =>
                {
                    self.installs.entry(arguments[0]).or_default().push(id);
                }
                GlobalWrite { global, .. } if global.core_var_of_link().is_some() => {
                    self.cells.entry(global.clone()).or_default().push(id);
                }
                Nominal {
                    operation: N::BindingRootSet,
                    arguments,
                } => {
                    if let Some(GlobalCell(g)) = defs[arguments[0].0] {
                        self.cells.entry(g.clone()).or_default().push(id);
                    } else {
                        self.work.push(id);
                    }
                }
                Nominal {
                    operation: N::DirectLinkDefine(link),
                    ..
                } => {
                    let (slot, definition) = crate::portable::hir::link_parts(*link);
                    self.slots.entry(slot).or_default().push(id);
                    if roots.links.contains(&definition) || roots.slots.contains(&slot) {
                        self.work.push(id);
                    }
                }
                Nominal {
                    operation: N::CoreNamedSet,
                    arguments,
                } if matches!(
                    defs[arguments[0].0],
                    Some(MakeClosure { .. } | MakeGeneralClosure { .. })
                ) =>
                {
                    self.installs.entry(arguments[0]).or_default().push(id);
                }
                // Even unused calls, reads that can throw, dynamic binding,
                // native dispatch and mutations of unknown owners are roots.
                _ => self.work.push(id),
            }
        }
        for (cell, writes) in &self.cells {
            if roots.cells.contains(&cell.import_name()) {
                self.work.extend(writes);
            }
        }
    }

    fn reference(&mut self, cell: &Global) {
        if let Some(writes) = self.cells.remove(cell) {
            self.work.extend(writes);
        }
    }

    fn dependencies(&mut self, op: &Operation) {
        use Operation::*;
        let mut pending = vec![op];
        while let Some(op) = pending.pop() {
            match op {
                GlobalRead(g) | GlobalCell(g) | GlobalBound(g) | GlobalWrite { global: g, .. } => {
                    self.reference(g)
                }
                DynamicScope { globals, .. } | AsyncDynamicEnter { globals, .. } => {
                    for g in globals {
                        self.reference(g);
                    }
                }
                Nominal {
                    operation: N::DirectLinkRead(link) | N::DirectLinkDefine(link),
                    ..
                } => {
                    let (slot, _) = crate::portable::hir::link_parts(*link);
                    if let Some(writes) = self.slots.remove(&slot) {
                        self.work.extend(writes);
                    }
                }
                MakeClosure { body, .. } => pending.extend(operations(&body.function)),
                MakeFuture { body, .. } => pending.extend(operations(&body.continuation.function)),
                MakeGeneralClosure { body, .. } => {
                    if let Some(class) = &body.rest_class {
                        self.reference(class);
                    }
                    for method in &body.methods {
                        pending.extend(operations(&method.function));
                    }
                }
                _ => {}
            }
        }
    }
}

fn operations(f: &Function) -> impl Iterator<Item = &Operation> {
    f.blocks
        .iter()
        .flat_map(|b| b.instructions.iter().map(|i| &i.operation))
}

pub(crate) fn retain(f: &mut Function, roots: &Roots) -> Result<(), Diagnostic> {
    let mut graph = Graph::default();
    let mut defs = vec![None; f.values.len()];
    for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
        defs[inst.result.0] = Some(&inst.operation);
    }
    graph.index(f, &defs, roots);
    let mut live = vec![false; f.values.len()];
    while let Some(id) = graph.work.pop() {
        if std::mem::replace(&mut live[id.0], true) {
            continue;
        }
        let Some(op) = defs[id.0] else { continue }; // block parameter
        graph.work.extend(operands(op));
        if let Some(writes) = graph.installs.remove(&id) {
            graph.work.extend(writes);
        }
        graph.dependencies(op);
    }
    for block in &mut f.blocks {
        block.instructions.retain(|i| live[i.result.0]);
    }
    escape::compact_values(f, &mut |_| Ok(()))
}
