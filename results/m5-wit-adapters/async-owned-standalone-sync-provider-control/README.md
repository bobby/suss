# Standalone async owners with a synchronous resource provider

The new selected test passes in35.334s, all4,205 inputs/HEAD/prerequisites
unchanged, compiler84162ddc. Two older tests are explicitly filtered; their
entire source prefix is byte-identical to41d and their complete default-stress
command is retained separately. This is not a whole three-test command.

Public AOT maps a constructor/read method synchronously and maps zero async
imports. Async source futures make/relay/close owners, with a synchronous stale
alias probe between calls. Original/observed each execute16 scopes: exact u64,
physical Rust Box address preserved through make/relay/native reads, old moved
and closed aliases rejected48times, explicit source close causing exactly16
canonical destructor attempts and16 backing drops,48native reads and one reused
native slot. Observed canonical allocations/journals/three-driver/result-lease
roots return to zero after every scope. No stale probe calls a native destructor.

Three actual artifact identities/two byte sequences and their full observer
prefix are retained. The selected public import is exactly the synchronous
resource provider, with no synthetic async host call. This focused control is
not10,000-scope stress, cancellation/fault, contextual/alias or complete
workspace evidence. The separate pure type-only default stress retains its own
precise scope and physical drop counters.
