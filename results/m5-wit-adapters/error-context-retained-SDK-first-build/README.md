# Development-patched SDK build

Actual locked Rust SDK guest build and standard componentization pass in 27.705 seconds at 931cc721 plus the retained new fixture sources. All 8,850 captured inputs and HEAD stay unchanged. The offline lock update, its original/final lock files and actual output are retained separately in lock-update/. Only the local wit-bindgen-rust 0.61.1 generator replaces its registry entry; shipped Suss dependencies stay unchanged.

Four actual core/component artifacts, 313 source snapshots, exact build manifest, patch, original generator source hashes, provenance and upstream licenses are retained. verify-bytes.py passes. The generator patch retains synchronous arguments with lexical guards and asynchronous arguments in their Subtask. It changes two upstream files; original export generation stays byte exact. This is a development-patched SDK control, not unmodified upstream SDK evidence.

Build/componentization does not prove Native entry, Source interoperability, ownership, stress or issue acceptance. Those remain separate executing checks; unsupported stock SDK failures remain retained.
