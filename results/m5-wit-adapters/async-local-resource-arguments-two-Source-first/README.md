# Two-Source local argument fixture: initial Rust failure

The actual command exits 101 in 2.883 seconds at `2d956c1b` plus captured test edits,
with all 7,765 initial inputs and HEAD unchanged. Rust rejects an array-map closure
that captures the Store: the fixture's error macro consumes that entire Store,
which cannot move out of an FnMut capture. No public AOT, components, JIT/Store or
program runtime cases execute. Zero artifacts or passing runtime cases are inferred.
Exact initial sources and raw diagnostics are retained (`python3 verify.py` verifies
bytes only). A separate fixture-only sequential counter-setup loop repairs the
Rust ownership error; production code is unchanged.
