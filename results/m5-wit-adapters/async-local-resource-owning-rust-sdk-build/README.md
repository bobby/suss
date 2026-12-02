# Pinned generated Rust owning caller: build and componentization

The actual locked build/standard componentization command passes in 38.210 seconds
at `2203a756` plus recorded fixture additions, with 8,702 unchanged initial inputs
and HEAD. It uses exactly wit-bindgen 0.61.1 and the checked SDK dependency lock.
All eight fixture-source hashes match the initial receipt and retained snapshots;
exact upstream license bytes, the standard componentizer source and root locked
workspace metadata are retained. Core/component output bytes and their manifest
hashes are included here.

This builds a Rust consumer only, not a resource provider. The Source template
will define actual local backing maps when separately compiled and composed.
No Suss program runtime, owning transfer, lifetime, cancellation/stress or whole
workspace/review acceptance is inferred from build/component validation alone.
