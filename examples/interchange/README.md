# Cross-language components

The same Suss application imports `step` from a C or Rust component.
The operation increments an unsigned 32-bit integer. Zero signals overflow.
The inverse example uses a C consumer and a Suss provider.

All fixture code here is original to this project. The shared CLJC
code uses `lambdaisland/ansi` at
[76a239f](https://github.com/lambdaisland/ansi/tree/76a239f820e8f85790cf5b578ad0f08c8e24cf75)
under [MPL 2.0](https://github.com/lambdaisland/ansi/blob/76a239f820e8f85790cf5b578ad0f08c8e24cf75/LICENSE.txt).
Only its portable color conversion is exercised. The package also has
functions with host-specific branches.

## Produce the foreign components

Run from this directory on Linux x86-64 with Clang 23.1.3, Rust 1.99.0
including the wasm32-wasip2 target, and wasm-tools 1.258.0.
The two toolchains generate separate core modules. Both use the same
scalar ABI and WIT packaging tools.

```sh
set -eu
mkdir -p target
linker=$(rustc +1.99.0 --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld
clang --target=wasm32 -O2 -c providers/step.c -o target/c.o
clang --target=wasm32 -O2 -c providers/client.c -o target/client.o
clang --target=wasm32 -O2 -c providers/wrong.c -o target/wrong.o
rustc +1.99.0 --edition 2024 --target wasm32-wasip2 --crate-type lib --emit obj -O providers/step.rs -o target/rust.o
for implementation in c rust client wrong; do
  world=provider
  export_name=step
  case $implementation in
    client) world=application; export_name=run ;;
    wrong) world=incompatible ;;
  esac
  stem=target/$implementation
  "$linker" -flavor wasm --no-entry --export="$export_name" "$stem.o" -o "$stem.core.wasm"
  wasm-tools component embed api.wit "$stem.core.wasm" -w "$world" -o "$stem.typed.wasm"
  wasm-tools component new "$stem.typed.wasm" -o "$stem.wasm"
  wasm-tools validate "$stem.wasm"
  wasm-tools component wit "$stem.wasm"
done
```

## Consume the components

Copy only `deps.edn`, `suss.lock.edn`, `api.wit`, `src`, `test` and the
four component files `target/{c,rust,wrong,client}.wasm` into the consumer.
The consumer uses Suss and Git. No C, Rust or packaging toolchain is needed.
Prefetch the Git commit before disconnecting. The source lock does not
authenticate local files, so obtain the provider outputs from a trusted
producer. For registry distribution, use pinned OCI coordinates.

```sh
suss -Srepro --locked -P
suss -Srepro --offline --locked deps check
suss -Srepro --offline --locked wit bind --package demo/api --world application --namespace demo.host -o target/views.edn
suss -Srepro --offline --locked wit bind --package demo/api --world application --namespace demo.host -o target/views.edn --check
suss -Srepro --offline --locked compile --build app --compile-fuel 1000000000
for impl in c rust; do
  suss -Srepro --offline --locked compose target/app.wasm --build "$impl" -o "target/$impl-app.wasm"
  for x in 41 4294967295; do
    suss -Srepro --offline --locked run --build "$impl" target/app.wasm --invoke run "$x"
    suss -Srepro --offline run "target/$impl-app.wasm" --invoke run "$x"
  done
done
```

Each pair should return 42 and then zero for overflow. The JSON plans
list the providers and remaining imports. Development runs link the
chosen provider on each invocation. Deliver the composed file alone for
standalone execution. These are native Wasmtime commands. Browser delivery
of composed providers is unsupported.

The third provider declares u64. Inspect the alternate basis to see the
signature mismatch before execution. A second negative case tries to
supply the C client itself as a provider. Its own import has no binding
or host grant. Both commands should fail.

```sh
if suss -Srepro --offline -A:wrong basis; then echo "unexpected acceptance" >&2; exit 1; fi
if suss -Srepro --offline -Sdeps '{:suss/components {demo/delegating {:local/root "target/client.wasm"}} :suss/builds {:denied {:world :app :providers {"step" {:component demo/delegating :export "run"}}}}}' compose target/client.wasm --build denied --plan; then echo "unexpected acceptance" >&2; exit 1; fi
```

## Call Suss from C

Compile the provider, then activate the inverse alias to add the new
component as a local dependency. Alias selections have separate bases.
The resulting component calls Suss from the C client's `run` export.

```sh
suss -Srepro --offline --locked compile --build provider --compile-fuel 1000000000
suss -Srepro --offline -A:inverse compose target/client.wasm --build inverse -o target/inverse.wasm
suss -Srepro --offline run target/inverse.wasm --invoke run 41
```

## Shared CLJC tests

The test alias adds only the test source tree. Use a separate consumer
directory for its lock because aliases participate in the lock identity.

```sh
clojure -Srepro -M:test -e "(require 'demo.math-test) (clojure.test/run-tests 'demo.math-test)"
suss -Srepro --offline -A:test deps update
suss -Srepro --offline --locked -A:test test --compile-fuel 1000000000
```

The shared tests cover the dependency and the pure Suss implementation.
The component runs above exercise generated imports and actual providers.
