Changed compiler source, standalone metadata-only check

This checks the changed compiler library's Rust types without Cargo or a shared cache write. Existing dependency RLIBs and embedded bootstrap bytes are read only. The old source identity is a compile-time placeholder solely for metadata emission: no resulting compiler or component executes, and this check cannot validate new bootstrap identity or resource behavior. Fresh normal Cargo/bootstrap/component execution remains required.

The first command atc2a7afec fails because the combined synchronous-function/resource-drop export chain is not an ExactSizeIterator. The separate corrected command atf4afe14f passes after materializing the export list. Existing unrelated compiler warnings remain in the raw log. Neither command is public-AOT/Wasm/native acceptance evidence.
