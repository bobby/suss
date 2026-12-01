# Canonical-call byte-audit harness compile failure

The command exits101 in0.520s, all4,186 inputs/HEAD/prerequisites unchanged.
The new byte-audit test indexes a Rust byte slice with the pinned parser's
`Range<u64>` rather than checked usize indices, producing E0277. No tests,
component generation, Macro witness or resource guard targets execute in this
run. The correction converts both checked parser offsets with usize::try_from.
Production compiler84162ddc is unchanged; earlier runtime results retain their
separate source qualifications and are not evidence that this command passed.
