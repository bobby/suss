# External-caller test: unavailable direct WAT dependency

The initial external-cancellation test fails during Rust compilation in1.708s with4,684unchanged inputs/HEAD. Its two wat::parse_str calls reference a crate that is not a direct dependency of this lean test target (E0433). Zero tests, components, Stores or runtime cases execute. Exact attempted source/WAT and raw command remain retained.

The fixture follows the existing repository approach instead: encode the retained WAT through the already pinned development tool, retain tool/output identities separately, and include the resulting fixture bytes in the executing Rust test. Encoding alone is not component validation, cancellation or ACK evidence. No production dependency or shipped Java/Node requirement is added.
