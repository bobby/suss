Initial actual mixed resource execution

At f1ebb750 the normal locked Cargo command rebuilds the compiler generator, compiler and both bootstrap phases, then passes all three mixed-resource integration tests: 3 passed, 0 failed/ignored/filtered. Total191.866s includes2m11sCargo build; test execution59.99s. All4175captured inputs/HEAD/prerequisites remain unchanged.

The Native Rust provider creates one owner, performs four borrowed method calls and one static call, retains its exact wideu64 value and physical identity through genuine pending ordinary I/O and GC, then explicit source-finally close deletes its backing exactly once. The single native operation drops and live backing returns to zero.

The unchanged independently generated Rust provider executes three exact-value scopes per original/allocator-observed Suss variant. It relays ownership back into a new carrier for the same physical Rust resource, rejects the moved source carrier without a provider effect, preserves identity/value through pending native I/O and GC, and closes each resource once. Each variant ends with21Rust calls,3opens/3drops,live0,exactdroporder[1,2,3],3nativeI/Odrops; the observed Suss canonical allocator returns to zero after every scope. Six Rust scopes plus the Native scope execute seven resource destructions and seven native-operation drops in total.

Pre-Macro authority has one effectful positive Macro witness and nine qualified negative cases. All modified WIT resolves; the invalid mappings/schemas/reserved resource namespace reject before Macro execution. This test produces no native artifacts.

The artifact manifest retains six actual blobs: five fresh Suss/composed blobs and one unchanged checked Rust provider. There is one exact observer-prefix proof and four exact nested-component proofs across two wrappers. Every outer section except the nested components is byte-identical between the wrappers. Provider source/checked-component identities are also validated by the test manifest. The Rust provider was NOT rebuilt by this command.

This initial success is not a complete resource acceptance or M5 completion claim. Concurrent owners, cancellation/already-awaited cleanup, complete argument atomicity, contextual/dependency/type-only provider execution, initializer/scope behavior, faults,10000-scope stress,freshRustprovider,affected/fullworkspace verification and required promotion review/finalCI remain separate requirements. The full #568 workspace CI is independent; its interrupted local serial baseline is retained separately as partial coverage only.
