# Canonical local owning-result caller encoding

This actual command passes in 0.008567 seconds with 6,318 unchanged inputs/HEAD at 0b19140c plus captured test additions. It uses the existing pinned wat 0.258 parser tool (retained source/hash), producing 2,533 bytes. Exact WAT/Wasm initial inputs and compressed output are retained.

This only encodes the canonical caller template with an empty Source placeholder. No Rust compilation, complete composition validation, JIT/Store/runtime or ownership/cancellation acceptance executes. The separately captured runtime command must establish those results.
