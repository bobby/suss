# Independent Rust calls with no selected Source async imports

Original MIT OR Apache-2.0 fixtures use pinned wit-bindgen 0.61.1. The provider is
an independent Rust owner of real CounterState allocations. The caller owns two
resources and submits recursively borrowed packets to Source async exports, which
park on Source completions instead of imported async I/O. The planned runtime
control must actually execute both Pending calls, every active/expired leaf,
separate caller drops, Source first outcomes/no-inline/duplicate handling, exact
u64/Unicode/NUL/addresses and projected reports. Build/validated components alone
are not runtime acceptance. The scalar and member fixtures remain unchanged.

The provider interface contains async functions for type compatibility, but the
Source selected world imports only its synchronous subset. A native wait call
is a hard runtime failure in this profile. Runtime evidence must prove the
Source component has no selected async imports and no native async I/O occurs.
