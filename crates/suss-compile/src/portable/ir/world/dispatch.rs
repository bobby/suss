//! A user protocol's native methods are stored on its original wrapper.
//! Retain every installation on an observable wrapper, including replacements
//! and fallback entries. A receiver's runtime type is never guessed here.
use super::*;

#[derive(Default)]
pub(super) struct NativeTables {
    initialized: BTreeSet<Global>,
}

impl NativeTables {
    pub(super) fn index(
        &mut self,
        function: &Function,
        defs: &[Option<&Operation>],
    ) -> HashSet<ValueId> {
        use Operation::*;
        let mut optional = HashSet::new();
        // Only writes in the entry block are guaranteed to precede later
        // units on every normal exit. Do not speculate through branches,
        // nested declarations, effects of a call or an opaque module.
        let mut keys = BTreeSet::new();
        for inst in &function.blocks[0].instructions {
            match &inst.operation {
                Nominal {
                    operation: N::BindingRootSet,
                    arguments,
                } => {
                    let Some(GlobalCell(cell)) = defs[arguments[0].0] else {
                        continue;
                    };
                    match defs[arguments[1].0] {
                        Some(Nominal { operation: N::Descriptor(0), arguments })
                            if cell.namespace() == "suss.internal.protocol-keys" && arguments.len() >= 2 =>
                        {
                            keys.insert(cell);
                        }
                        Some(MakeGeneralClosure { captures, .. })
                            if cell.namespace() == "suss.internal.protocol-natives"
                                && !captures.is_empty() && captures.iter().all(|id| {
                                    matches!(defs[id.0], Some(Nominal { operation: N::LiveDispatcher, arguments })
                                        if optional.contains(id) &&
                                        matches!(defs[arguments[1].0], Some(GlobalCell(g)) if g == cell))
                                }) =>
                        {
                            self.initialized.insert(cell.clone());
                        }
                        _ => {}
                    }
                }
                // The generated key has a nonempty descriptor schema, and
                // the other operand is a real cell. Construction only allocates.
                Nominal {
                    operation: N::LiveDispatcher,
                    arguments,
                } if matches!(defs[arguments[0].0], Some(GlobalRead(key)) if keys.contains(key))
                    && matches!(defs[arguments[1].0], Some(GlobalCell(g))
                            if g.namespace() == "suss.internal.protocol-natives") =>
                {
                    optional.insert(inst.result);
                }
                GlobalRead(g) if self.initialized.contains(g) => {
                    optional.insert(inst.result);
                }
                Nominal {
                    operation: N::NativeSet(_),
                    arguments,
                } if optional.contains(&arguments[0])
                    && matches!(defs[arguments[0].0], Some(GlobalRead(_)))
                    && matches!(
                        defs[arguments[1].0],
                        Some(MakeClosure { .. } | MakeGeneralClosure { .. })
                    ) =>
                {
                    optional.insert(inst.result);
                }
                _ => {}
            }
        }
        optional
    }
}
