# Pinned SDK error-context controls

This original Rust provider/consumer fixture isolates the pinned wit-bindgen
0.61.1 error-context routes before relying on them in Suss adapters. Five modes
exercise canonical construction/debug/drop with independently retained incoming
copies, synchronous exported construction, asynchronous exported construction,
synchronous relay and asynchronous relay. Results use an envelope with a u32 tag
and an error-context field, requiring an indirect canonical result. The separate
`wit-error-context-scalar-probe` retains the pinned generator failure for direct
synchronous scalar returns; that profile is not relabeled as supported. The runtime harness uses a fresh Store
for each mode and sixteen varied scopes per mode. Equal debug strings do not
prove context identity. Retained map counts observe SDK wrappers, not global
refcounts or physical global-context destructor calls. Neither component contains
Suss; this fixture alone does not establish Suss interoperability or stress gates.

The lock starts from the existing pinned SDK fixture's registry entries with only
the two local workspace package names changed. The actual `--locked` build must
validate this graph; exact commands, failures and source qualifications belong
in separate per-run captures. Exact upstream license bytes and their digests are
retained in `licenses/` and `license-provenance.json`.

From the repository root, build with explicit output directories:

```sh
python3 tests/fixtures/wit-error-context-controls/build.py \
  --compiler-root "$PWD" --guest-target /tmp/suss-error-context-sdk-target \
  --output /tmp/suss-error-context-sdk-components
```

This performs the locked Rust build and standard wit-component componentization,
with source/core/component hashes. It executes no runtime profile. The native
harness verifies those source and component identities before composition. An
unexpected native/VM error consumes the entire Store before Native-only traces;
no guest diagnostics, cleanup, GC, recovery or replay follows an uncertain error.
A later mode uses a fresh Store. Successful encoding or validation is not runtime
acceptance; raw execution captures govern supported routes.
