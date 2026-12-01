# Generated ordinary Rust caller initial fixture failure

The locked wasm32 Rust build fails in0.313s with all4,484 captured inputs/HEAD unchanged at0082c357 plus retained fixture changes. Pinned wit-bindgen0.61.1 async imports take the Packet by value; the initial caller supplied a reference. Both run/run-alt calls report E0308. No core/component output, Source compilation, Wasmtime execution or GC is reached. Complete fixture/production/native test sources and raw command/receipt/log are retained. The next fixture revision removes those two borrows without changing production behavior.
