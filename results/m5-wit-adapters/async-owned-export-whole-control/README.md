# Ready owned-export cancellation and concurrent export controls

All **seven tests in the complete owned-resource target pass in 302.206 seconds**,
with all 4,401 captured inputs, HEAD and prerequisites unchanged. Compiler source
is `27840529`; this coverage change needs no production fix. Normal import,
source-child cancellation and concurrent own-export controls have explicit
16-scope overrides. The new Ready-root control uses its sixteen-scope default.

A real canonical caller constructs actual own inputs through the provider's
constructor, forwards them as own parameters, cancels A only when its actual
source root is exactly Ready1, and returns B through canonical own task.return
into a typed native resource. The source retains A's claimed result alias before
handoff. After ACK, the source root remains Ready; the retained alias reads the
exact wide value and closes once. B remains pending until then and returns the
same physical Box for caller disposal, with no Source canonical destructor.
Across same/different exports and original/observed Suss, all64 Ready-root scopes
vary payloads on independent five/seven-value cycles:256 backing/I/O drops and
64 Source canonical destructor attempts. Actual allocation/journal/driver/lease
roots return to baseline. Reusable native/lease slots remain bounded.

The normal own-export control now overlaps two typed caller round-trips, with
independent wide payload cycles and opposite completion orders. It checks old
input aliases both before and after await, exact physical identities, first
caller disposal while the second remains pending, zero Source canonical drops
and zero final observed roots. It completes sixteen pair scopes per variant:
64 backing/I/O drops. Its new default is10,000; that default is NOT run here.

The other five tests, including all twelve previous actual event6 cases,
returned-receipt races and both cancellation-created/unclaimed cleanup variants,
also pass. Shared exact-nested caller composition and nested Result error
handling are exercised. Twenty-three actual artifacts/nine Source observer
prefixes are retained. Neither composed observed caller is a prefix of its
original; its exact nested Suss bytes are asserted. The checked WAT reproduces
its binary exactly using the separately qualified development parser. Earlier
compilation setup failure and focused controls remain in separate directories.
This is not complete #571 or workspace acceptance.
