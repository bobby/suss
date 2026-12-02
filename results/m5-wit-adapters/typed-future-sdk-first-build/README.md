# Pinned SDK future control build

Actual locked guest Rust build and standard componentization pass in 24.293 seconds at 9cf65c5a plus the retained fixture/control source, all 5,348 inputs and HEAD unchanged. Two actual core/component artifacts, exact build manifest and 331 source snapshots are retained. verify-bytes.py passes.

The recorded offline workspace-only lock update changes the old fixture package entries to one new control package while preserving all 34 registry package entries, exact versions/checksums/dependencies. A preceding metadata --no-deps command did not update the lock and remains separately qualified as a no-op. The SDK generator is unmodified wit-bindgen 0.61.1; exact upstream licenses/provenance are retained.

This is successful SDK compilation/componentization only. Six-mode endpoint lifecycle runtime controls have not yet executed, and no Suss typed endpoint, stress or issue acceptance is implied.
