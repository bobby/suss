# Independent Rust resource guest

This original MIT OR Apache-2.0 fixture defines canonical resource state in a
separate Rust guest. `wit-bindgen` 0.61.1 generates its resource bindings from
`api.wit`; the isolated Cargo lock retains the exact dependency graph. Upstream
generator/tool licenses are retained in `licenses/`.

Construction assigns an independent identity. Guest counters record calls,
construction, destruction, live resources and destructor order. Statistics reads
do not increment the call counter. `app.sus` forwards typed operations through
compiled Suss; Rust supplies the resource implementation rather than a source
equality or printing oracle.

The fixture is a development oracle, not shipped application code. Its scope is
synchronous resource interoperability. General async cancellation, future/stream
values and Suss-defined exported resources require their own adapters and tests.
