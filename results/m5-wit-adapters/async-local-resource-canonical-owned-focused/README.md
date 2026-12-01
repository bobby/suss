# Canonical owning-result fixture: initial Rust failure

The actual command exits 101 in 2.748 seconds with 6,498 unchanged initial inputs
and HEAD at `0b19140c` plus captured test edits. Rust rejects the fixture callback
at line 472 because `Accessor::get` needs a mutable callback binding. This occurs
before public AOT, component creation, JIT/Store or any runtime case. Zero artifacts
and no passing/failed runtime test outcomes are inferred. The full raw compiler
error and exact initial source snapshots are retained; `python3 verify.py` verifies
the bytes, not runtime acceptance. The subsequent fixture-only binding repair is
a separate command. No production compiler change is implicated by this error.
