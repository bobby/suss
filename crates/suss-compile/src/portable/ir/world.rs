//! Reachability across ordered source units or the trusted Runtime image. Only the
//! initializer is sliced. A reachable closure retains every method, branch,
//! nested closure and continuation, including targets of indirect calls.
use super::*;
mod dispatch;
mod trace;
use crate::portable::hir::Nominal as N;
use std::collections::{BTreeMap, BTreeSet};
pub(crate) use trace::Trace;

#[derive(Default)]
pub(crate) struct Roots {
    pub cells: BTreeSet<String>,
    pub slots: BTreeSet<usize>,
    pub links: BTreeSet<usize>,
}

// Each SSA result also names the action that produced it. Source dependencies
// go backwards. Publishing a root or installing a method adds the reverse
// edge from the thing being initialized to its initializer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Node(usize, ValueId);

#[derive(Default)]
struct Graph {
    tables: dispatch::NativeTables,
    cells: BTreeMap<Global, Vec<Node>>,
    slots: BTreeMap<usize, Vec<Node>>,
    installs: HashMap<Node, Vec<Node>>,
    work: Vec<Node>,
}

impl Graph {
    fn index(&mut self, unit: usize, f: &Function, defs: &[Option<&Operation>], roots: &Roots) {
        use Operation::*;
        let optional = self.tables.index(f, defs);
        for block in &f.blocks {
            match &block.terminator {
                Terminator::Jump { arguments, .. } => {
                    self.work.extend(arguments.iter().map(|v| Node(unit, *v)))
                }
                Terminator::Branch { condition, .. } => self.work.push(Node(unit, *condition)),
                Terminator::Throw(v) | Terminator::Return(v) => self.work.push(Node(unit, *v)),
            }
        }
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            let id = Node(unit, inst.result);
            match &inst.operation {
                Nominal {
                    operation: N::NativeSet(_),
                    arguments,
                } if optional.contains(&inst.result) => {
                    let Some(GlobalRead(owner)) = defs[arguments[0].0] else {
                        unreachable!()
                    };
                    self.cells.entry(owner.clone()).or_default().push(id);
                }
                _ if optional.contains(&inst.result) => {}
                Literal(_) | MakeClosure { .. } | MakeGeneralClosure { .. } | GlobalCell(_) => {}
                // The descriptor and class are private allocations. A method
                // installation can be dropped only with its fresh owner.
                // Extensions through a cell or a computed receiver are roots.
                Nominal {
                    operation:
                        N::Descriptor(_)
                        | N::CoreDescriptor
                        | N::CoreStaticsDescriptor
                        | N::CoreConstructibleDescriptor
                        | N::CoreClosedDescriptor
                        | N::Class,
                    ..
                } => {}
                Nominal {
                    operation: N::InlineMarker | N::Marker | N::Set | N::ObjectSet,
                    arguments,
                } if matches!(
                    defs[arguments[0].0],
                    Some(Nominal {
                        operation: N::Class,
                        ..
                    })
                ) =>
                {
                    self.installs
                        .entry(Node(unit, arguments[0]))
                        .or_default()
                        .push(id);
                }
                GlobalWrite { global, .. } if global.core_var_of_link().is_some() => {
                    self.cells.entry(global.clone()).or_default().push(id);
                }
                // Binding eligibility is observable through the same cell
                // as its root. A live cell needs all of its ordered writes.
                Bitwise {
                    operation: super::Bitwise::EnableBinding | super::Bitwise::DisableBinding,
                    arguments,
                }
                | Nominal {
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
                    self.installs
                        .entry(Node(unit, arguments[0]))
                        .or_default()
                        .push(id);
                }
                // Even unused calls, reads that can throw, dynamic binding,
                // native dispatch and mutations of unknown owners are roots.
                _ => self.work.push(id),
            }
        }
    }

    fn seed(&mut self, roots: &Roots) {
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

pub(crate) fn referenced_cells(f: &Function, cells: &mut BTreeSet<String>) {
    use Operation::*;
    let mut work = vec![f];
    while let Some(f) = work.pop() {
        for op in operations(f) {
            match op {
                GlobalCell(g) | GlobalRead(g) | GlobalBound(g) | GlobalWrite { global: g, .. } => {
                    cells.insert(g.import_name());
                }
                DynamicScope { globals, .. } | AsyncDynamicEnter { globals, .. } => {
                    cells.extend(globals.iter().map(Global::import_name))
                }
                MakeClosure { body, .. } => work.push(&body.function),
                MakeFuture { body, .. } => work.push(&body.continuation.function),
                MakeGeneralClosure { body, .. } => {
                    if let Some(g) = &body.rest_class {
                        cells.insert(g.import_name());
                    }
                    work.extend(body.methods.iter().map(|m| &m.function));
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

pub(crate) fn retain(
    f: &mut Function,
    roots: &Roots,
    trace: Option<&mut Trace>,
) -> Result<(), Diagnostic> {
    retain_units(&mut [f], roots, trace)
}

pub(crate) fn retain_sources(
    functions: &mut [&mut Function],
    roots: &Roots,
    trace: Option<&mut Trace>,
) -> Result<(), Diagnostic> {
    // The ordered loader drops each eval result. A trailing def must not
    // become an accidental root. Changes to effects are handled by index(),
    // and only top-level returns are rewritten, never those inside closures.
    for f in functions.iter_mut() {
        for block in &mut f.blocks {
            if let Terminator::Return(result) = &mut block.terminator {
                let span = f.values[result.0].span.clone();
                *result = ValueId(f.values.len());
                f.values.push(Value {
                    ty: Type::Nil,
                    span: span.clone(),
                });
                block.instructions.push(Instruction {
                    literal_site: None,
                    result: *result,
                    operation: Operation::Literal(Literal::Nil),
                    span,
                });
            }
        }
    }
    retain_units(functions, roots, trace)
}

fn retain_units(
    functions: &mut [&mut Function],
    roots: &Roots,
    trace: Option<&mut Trace>,
) -> Result<(), Diagnostic> {
    let mut graph = Graph::default();
    let mut defs = Vec::new();
    let mut live = Vec::new();
    for (unit, f) in functions.iter().enumerate() {
        let mut local = vec![None; f.values.len()];
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            local[inst.result.0] = Some(&inst.operation);
        }
        graph.index(unit, f, &local, roots);
        defs.push(local);
        live.push(vec![false; f.values.len()]);
    }
    graph.seed(roots);
    let mut parents = trace.as_ref().map(|_| {
        graph
            .work
            .iter()
            .map(|&node| (node, None))
            .collect::<HashMap<_, _>>()
    });
    while let Some(node @ Node(unit, id)) = graph.work.pop() {
        if std::mem::replace(&mut live[unit][id.0], true) {
            continue;
        }
        let Some(op) = defs[unit][id.0] else { continue }; // block parameter
        let start = graph.work.len();
        graph
            .work
            .extend(operands(op).iter().map(|v| Node(unit, *v)));
        if let Some(writes) = graph.installs.remove(&node) {
            graph.work.extend(writes);
        }
        graph.dependencies(op);
        if let Some(parents) = &mut parents {
            for child in &graph.work[start..] {
                parents.entry(*child).or_insert(Some(node));
            }
        }
    }
    if let (Some(trace), Some(parents)) = (trace, parents) {
        trace.record(functions, &defs, &parents, roots);
    }
    for (f, live) in functions.iter_mut().zip(live) {
        for block in &mut f.blocks {
            block.instructions.retain(|i| live[i.result.0]);
        }
        escape::compact_values(f, &mut |_| Ok(()))?;
    }
    Ok(())
}
