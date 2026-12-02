# Pinned SDK control initial generator failure

The actual SDK build command exits 1 in 0.253 seconds at 6a6db3ad with all
4,990 inputs and HEAD unchanged. Cargo's locked wasm build reaches the provider,
but wit-bindgen 0.61.1's proc macro panics with `assertion failed: sig.retptr`.
Generated `exports`/`export!` declarations are consequently absent. No component
manifest, component artifact, composition or runtime case is produced. The exact
attempt and 255 source snapshots are archived before changing any fixture.

The interface contains several signatures. This attempt alone does not isolate
which one triggers the generator assertion. A separate minimal scalar-return
probe is the next diagnostic. No Suss implementation, SDK route or lifetime
semantics is inferred from this failed build.
