# Generated fixture native harness compilation

The new native linker needs an explicit Arc<Mutex<RustGate>> state type before its concurrent closure can use ctx.data(). This Rust type-inference error prevents test compilation. No generated/composed component executes, and this is not a pinned ABI failure or interoperability success. The following run supplies the explicit linker type and retains a separate receipt.
