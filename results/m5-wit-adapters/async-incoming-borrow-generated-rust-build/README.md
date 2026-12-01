# Incoming borrowed exports: pinned independent Rust build

The actual locked SDK build and both standard componentizations pass in 22.723
seconds with 4,593 unchanged inputs/HEAD c9ecf32d. The provider exports an async
borrowed receiver method and the independent caller retains two owning counters
while lending borrowed handles across two pending calls, using owned pinned
future boxes so each completed borrow ends before caller disposal. The generated
async imported function accepts the actual borrowed Rust counter reference.

Two actual core modules and two validated components, their source/byte hashes,
exact attempted SDK/WIT/license/build sources and frozen receipts/log are retained
before copying generated outputs into the fixture. Standalone verifiers pass.
No Suss AOT lifetime implementation, composed program runtime, Source/physical
identity/cancellation result or 10,000-scope default acceptance is claimed by this
build. The separate public-AOT failure remains the preimplementation boundary.
