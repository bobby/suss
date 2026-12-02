# Independent caller of Source-defined asynchronous resources

Original MIT OR Apache-2.0 fixture with wit-bindgen pinned to0.61.1. The Rust
consumer imports the Source service for real constructors, ordinary getters,
asynchronous borrowed receiver methods/statics and recursive borrowed records,
options, lists, results and tuples. Source defines and owns the backing state;
there is no Rust resource provider or imported Rust Box address standing in for
local state identity. The caller independently decodes wide values, Unicode/NUL,
nominal IDs, reports and errors, retains ownership and performs canonical Drop
while an unrelated call remains Pending. Source checks its actual map identity.

Source implementations can await Native I/O or Source completions with zero
selected async imports. The consumer includes both modes; actual runtime controls
must compose the selected Source artifact and this independently generated guest,
with exact source/component/composition hashes and qualified Pending GC gates.
A prepared fixture or build/componentization alone establishes no runtime support.
