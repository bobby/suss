# Standalone owned-resource Rust fixtures

Original MIT OR Apache-2.0 provider/caller fixtures use pinned wit-bindgen0.61.1
canonical glue. The provider has no imports; Suss imports only its synchronous
storage interface. The caller imports storage, the Suss API and provider statistics.
The composed public component needs no host imports. Neither an integer carrier
nor a dummy asynchronous host function substitutes for a WIT resource.

The provider owns real CounterState allocations. Separate identity, exact u64 and
Wasm32 state-address methods let the independent caller check unchanged physical
backing through a direct Suss relay and nested option/list/record/tuple/result
values. It explicitly drops returned owners; typed errors make Suss close input
owners. Statistics check real state Drop counts and zero live owners after each
healthy scope. The caller checks that the source's old returned-owner alias is
moved. Caught source exceptions carry the owned packet back to Rust unchanged; a source
catch counter is independently checked before/after each nested call.

The intended corpus uses independent5/7 wide values,3 shapes,11 typed errors and
13 caught-source-error cycles. It includes u64::MAX, Unicode and Some-empty/None.
The sixteen-scope control includes a two-owner caught payload at scope15. These
futures use no provider I/O: immediate Ready paths do not establish canonical
cancellation or awaited I/O. Suss allocator/journal/driver/lease observations do
not measure the generated Rust guests' entire heap.

Fresh locked builds and componentization must precede installing the checked
components/manifest. The integration target verifies every manifest source hash
and checked binary even when an explicit fresh-component override is provided.
Original/observed Suss components remain exact prefixes; outer compositions retain
all three exact nested components and are not prefixes. Any unexpected trap
consumes the entire failed Store before reporting the error, with no guest
statistics call or recovery afterward.

Source and lock structure are adapted from the repository's
`wit-async-owned-rust` fixture. Generated runtime dependencies retain their
upstream MIT/Apache licenses under licenses/; fixture source remains original
project code. The per-run build and execution records retain their separate qualifications.

Rebuild with `python3 tests/fixtures/wit-standalone-owned-rust/build.py --output target/probe/wit-rust-component/standalone-owned`.
The output directory retains both raw core modules, validated components and a
source/component hash manifest. The repository integration test accepts fresh
components through `SUSS_STANDALONE_OWNED_RUST_PROVIDER` and
`SUSS_STANDALONE_OWNED_RUST_CONSUMER`; `SUSS_STANDALONE_OWNED_RUST_SCOPES=16`
selects a focused control, while its default is10,000 per original/observed variant.
