# Locked standalone Rust fixture builds

At frozen clean0565bafe the actual build script completes in1.490s, all4,345
source/HEAD/prerequisite inputs unchanged. It builds both isolated wasm32 guests
with locked wit-bindgen0.61.1 and runs the repository's normal validated
componentizer on both actual core modules. Cached dependencies do not substitute
old guest outputs; source hashes and actual core/component bytes are retained.

Provider core43,155B and component45,113B; consumer core263,475B and component
265,980B. The manifest records all nine source/workflow inputs and both raw-core
and component hashes. Exact source inputs, raw cores/components, commands and
receipts are retained. This is build/validation evidence, not execution or
standalone interoperability acceptance. The generated guests still require
actual composition with Suss and runtime checks.
