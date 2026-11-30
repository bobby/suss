# Locked generated Rust async ownership fixtures

Both isolated workspace members compile for wasm32-unknown-unknown with --locked. The normal locked wit_interop_componentize example validates both actual generated components, retained here alongside their exact core inputs. All seven source file hashes and all actual core/component byte hashes are recorded. The final consumer source removes only its temporary preparation doc comment; the regenerated component is bit-identical to the preceding built component. Earlier consumer alias compilation failure is explicitly retained.

This is build/componentization evidence only. Actual composed execution, healthy lifetime/counters, stress and fault containment remain separate test gates.
