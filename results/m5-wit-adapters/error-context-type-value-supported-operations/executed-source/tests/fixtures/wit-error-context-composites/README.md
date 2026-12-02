# Pinned SDK caller for composite error-context boundaries

Original Suss test fixture, MIT OR Apache-2.0. wit-bindgen 0.61.1 generates a Rust caller for seven direct/alias/record/tuple/list/option/result shapes through synchronous and asynchronous Source exports. Returned envelopes force structured signatures; the SDK-only scalar-return limitation has its separate fixture.

The caller constructs actual SDK contexts, sends recursive values through Source and reads returned copies after explicit Source close. Wide signed/unsigned values and Unicode/NUL/empty strings are independently decoded in Rust. The fixture's build is distinct from composition/runtime evidence. Unsupported toolchain routes must keep their actual failure qualifications.

```sh
python3 tests/fixtures/wit-error-context-composites/build.py \
  --compiler-root "$PWD" --guest-target /tmp/suss-wit-composite-guest \
  --output /tmp/suss-wit-composite-caller
```

Builds use a separate locked workspace with the same registry graph as the existing pinned error-context controls. Exact upstream license bytes and provenance are retained. No Java dependency or Suss compiler change is part of this SDK build.
