# Independent Rust caller of Source-defined owning resources

Original Suss fixture, MIT OR Apache-2.0. This consumer uses exactly pinned
`wit-bindgen = 0.61.1` and a locked dependency graph. It implements no resource
provider: the composed Suss component defines the actual resource and backing map.
The SDK's generated owning wrappers enforce moves; transferred inputs are not reused.

The caller transfers record/option owning handles alongside independently decoded
wide integers, Unicode/NUL strings and list/tuple fields through freestanding and
static async exports. Both completion orders retain a Pending sibling while the
first returned owner is really dropped. Source checks map identity and moved aliases.
Native-Pending and zero-selected-async-import Source-completion signatures have
separate runtime cases; encoding/building is not execution evidence.

Build with `python3 build.py --guest-target PATH --output PATH` from the repository.
The builder uses the standard locked componentizer, retains core/component hashes
and verifies all eight declared source hashes. The generated `consumer.wasm` and
`manifest.json` must be validated and then executed with the actual Source component.

Exact upstream MIT, Apache-2.0 and Apache-2.0 with LLVM exception license bytes are
retained under `licenses/`, as in the existing pinned local-resource fixture. They
cover embedded generated/runtime/support code; no JVM dependency ships.
