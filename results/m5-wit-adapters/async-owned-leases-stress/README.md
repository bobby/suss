# Default owned handoff and Ready/unclaimed cancellation stress

The complete three-test target passes at clean9fbf155d in1319.887seconds. All4190
inputs, HEAD and prerequisites remain unchanged. No scope overrides: normal
import scopes and Source-child cancellation scopes each use their10000defaults,
for EACH original/observed variant. Fresh compiler source70f3e4bc. All six actual
emitted components and all three exact observer prefixes are retained.

Normal import pairs independently vary wide values, relay/consume/typed-error
outcomes and opposite completion orders. Physical Box identity and old-alias
invalidation are checked through actual pending native I/O and GC. Each variant
completes10000pair scopes with20000resource backing and20000I/O drops, bounded to
two native resource slots. The observed variant reads zero canonical allocations,
operation roots, driver state and live lease rows after every scope; lease
capacity remains at most two.

Source-child cancellation independently varies target and sibling wide values.
A guest probe confirms the owned result Ready without claiming it; Pending source
resolve/reject are protected, and Ready resolve/reject/cancel are false/no-ops.
The child awaits different I/O when its parent cancels it and catches cancellation
as an exact declared result. Only that child's unclaimed owner is retired while
the sibling remains pending. Each variant completes10000scopes with40000resource
backing and40000I/O drops, using at most four native resource slots. The observed
variant verifies actual lease rows2before cancellation,1for the sibling,0after
cleanup at capacity2, plus zero canonical/operation/driver state after every scope.
Original variants have independent native/table/identity traces but do not read
adapter counters. One owned async export round-trip per variant also passes,
with caller disposal of the same physical Box and observed healthy retirement.

The repeated corpora together check120000backing/I/O drops, plus two caller-owned
export drops. These runs do not establish canonical event6/returned-unlifted or
cleanup-created owned-future races, nested/context/authority/atomicity completeness,
generated Rust async-owned interoperability, native/VM faults, complete workspace
acceptance or promotion gates. In particular, the inspected cleanup-created lease
ownership concern needs its own executed regression before any fix/claim.
