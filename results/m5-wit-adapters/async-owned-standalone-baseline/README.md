# Standalone owned async export baseline

At `0c17cee560aa20b8f6debd88ebda2249731271f2`, unchanged production compiler
`278405294be8dbb1ba2c7d5616f433971d7b7ead905f47d8e9c2fedd7e82807d`, the actual
focused Cargo command compiles its Rust harness and executes one failing test.
Public file AOT rejects with the missing standalone owned-export adapter
diagnostic. The selected world has only a type-only resource provider and two
async freestanding exports; both synchronous and async host function mappings
are empty. The source uses nested source futures.

The command exits 101 in 146.129s, with 4,171 inputs, HEAD and prerequisites
unchanged. Zero tests pass; one fails; none are ignored or filtered. Generated
component validation/instantiation and the intended direct/nested physical owner,
exact integer/Unicode and explicit caller disposal checks are UNREACHED. This is
the failing regression before implementation, not successful ownership evidence.
Raw command/source receipt and log are retained separately.
