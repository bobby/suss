# Local declaration authority: initial diagnostic expectation failure

The actual command exits 101 in 33.109 seconds with 7,403 unchanged initial inputs
and HEAD at `0b19140c` plus test additions. Rust compiles; the supported named-method,
zero-async-import Macro witness passes. The first missing-member mapping rejects
with the singular selected-callable diagnostic before Macro expansion, but the
fixture wrongly expects the plural complete-mapping diagnostic. The assertion
fails before the remaining profiles execute. Zero artifacts or program runtime
cases execute; no complete phase matrix is inferred. Raw commands/logs and exact
sources are retained. A separate fixture repair distinguishes the standalone
ordinary route (which permits root-function inference but still requires interface
members) from the complete pending/owning routes. No production change is needed.
