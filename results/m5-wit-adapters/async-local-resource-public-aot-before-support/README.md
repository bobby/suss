# Public file-AOT baseline for Source-defined async resources

Actual FAIL in 133.744 seconds with 4,348 unchanged inputs/HEAD ddbcec35,
compiler 379cf2c. Rust compilation succeeds, and the one regression executes
all sixteen public file-AOT calls before its final assertion fails. Zero tests
pass, one fails, with zero ignored/filtered cases. There are no components or
program runtime cases. All 263 compared production source hashes match the
parent incoming-borrow compiler; no production change precedes this baseline.

Profiles are async methods with implicit borrowed self, explicit borrowed async
statics, and freestanding borrowed/owning transfers, each through named/canonical
defining interfaces with/without a selected pending async import. Before every
AOT call, the test resolves upstream kinds, the real local resource owner and
complete mappings. Only explicit dropped/wait functions are imported: no world
use or hidden imported provider can substitute for a local resource definition.

Four method/static cases without pending imports reject at the ordinary resource
function adapter. The other twelve reject at the explicit local lifetime gate.
The standalone verifier reconstructs every exact Source/WIT input from the frozen
regression and compares its actual printed digest and selected mappings. Relevant
compiler, carrier/local-backing, scope, wrapper and fixture inputs retain their
initial hashes. All sources are archived before any production implementation.

Run python3 verify-baseline.py. This is an actual compiler refusal, not a Rust
preparation failure or an encoding-only inference. It establishes neither a
component's validity nor deeper runtime ownership, suspension, cancellation,
cleanup, nominality, allocation, interoperability or default stress behavior.
