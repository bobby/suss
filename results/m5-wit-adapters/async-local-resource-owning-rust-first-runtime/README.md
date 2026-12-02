# Independent generated Rust owning-resource runtime

The actual command passes one test (sixteen filtered) in 141.382 seconds at
`2203a756` plus recorded fixture/helper additions, compiler `a46ca886`. All 8,902
initial inputs/HEAD remain unchanged. An explicit sixteen-pair override runs eight
freestanding/static × Native-Pending/Source-completion × original/observed variants:
128 overlapping pairs, 256 owning inputs, 256 owning returns and 256 actual caller
canonical Source destructors. Callees never dispose those returned caller owners.

The pinned wit-bindgen 0.61.1 caller consumes its Rust input wrappers into record/
option packets, then independently checks returned Source identity, wide integers,
Unicode/NUL strings and list/tuple data. It never reuses a handed-off handle.
Actual Source map identity survives suspension/GC; old Source owning aliases expire
after canonical return. Real Drop of the first returned owner preserves the other
Pending call. The zero-selected-async-import profiles await actual Source completion
objects; Native-Pending profiles execute real Native I/O.

GC distinguishes 128 Native wait entries, 256 actual post-Pending gates, 256 Source
destructor callbacks and 128 returns. Totals include 128 Native I/O operations and
128 Source completions. Canonical/operation/result/driver/local backing observations
retire within bounds; these counters do not measure whole heaps/RSS.

Nine artifacts, two exact Source prefixes, eight pinned SDK source hashes, four
exact Source/Rust-consumer compositions and two reconstructed Source/WIT profiles
verify (`python3 verify-owning-SDK.py`). There is no Rust resource provider replacing
Source state. The separate locked build/componentization capture retains core bytes,
tool/lock/source provenance and exact upstream license bytes, without runtime claims.

This explicit sixteen-pair execution does not certify 10,000-pair defaults, other
cancellation/input/fault matrices, complete final-head workspace verification, issue
completion or independent promotion review. Production compiler code is unchanged.
