# Default standalone owned async relay stress

The complete two-test standalone target passes in82.857s at frozen clean
`41d5433fe16ddd6a60f6469c23e5477975ff6b4e`, compiler84162ddc. All4,198
inputs/HEAD/prerequisites remain unchanged. The scope override is explicitly
unset: original and observed variants each execute10,000 scopes, with two-owner
Some-full, Some-empty and None shapes; independent5/7 wide payload cycles; exact
Unicode; direct and nested source-future relays; original physical Rust Box
identity and explicit typed caller disposal.

Each variant disposes13,334 physical backings (26,668 total), with two reused
native table slots. The observed variant checks zero canonical allocations,
import journals, driver roots and owned-import result leases after every scope.
The public world imports only its type-only resource provider, and its byte
audit finds no canonical host call. Three actual artifact identities/two byte
sequences and the full observer prefix are retained, not reconstructed.

This fixture has no provider I/O and does not establish external pending I/O,
canonical event6 cancellation, typed-error cleanup, source alias rejection,
contextual-provider, native/VM fault or complete workspace acceptance. The
supported-schema Macro witness also passes; that is phase evidence, not another
resource execution. Broader standalone acceptance remains separate.
