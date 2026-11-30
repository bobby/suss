# First locked generated Rust build

The copied isolated lock resolves with --locked. Provider compilation succeeds; consumer compilation fails because the world-level `use storage.{parcel}` already generates the root Parcel alias, and the original caller source imports that same name a second time. This is a fixture Rust namespace error, not a pinned async-own ABI blocker. No component is validated or executed by this build. The corrected caller uses the generated root alias; subsequent build/componentization/execution remain separate evidence.
