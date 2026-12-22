# Browser packages

A browser library exposes a WIT world. Write Suss functions with the usual
[WIT source bindings](wit-values.md#source-bindings). The native compiler
builds the component and packages its core Wasm modules, an ES module loader,
TypeScript declarations and notices. Neither compilation nor serving the
directory requires a Node process.

## Compile a library

From the repository root, with the built `suss` on PATH, run

```sh
cd tests/browser/package
suss compile --target browser -n counter -o dist/
```

Namespace mode reads `world.wit` in the current directory by default. Use
`-w`, `--wit-world`, `--src`, `--import` and `--export` as for ordinary
component compilation. File mode takes both a source path and `-w`. The
default browser destination for these modes is `dist/`.

For a project, choose `:target :browser` on a world and use a directory as
its output. Keep each world’s output outside other package directories.
The CLI validates all selected packages before publishing project output.
Ordinary worlds keep producing component files. The CLI option
`--target browser` requests browser packaging for all selected project worlds.
The browser target does not accept a command entry point (`--main`).

```clojure
{:src-paths ["src"]
 :worlds {:counter {:namespace counter
                    :target :browser
                    :wit "world.wit"
                    :wit-world "library"
                    :output "dist"}}}
```

Serve the whole directory over HTTPS or localhost, with module scripts
served as JavaScript. Keep adjacent assets together, including the manifest
and license files. From a module script in a page beside the directory, run

```js
import { initialize } from "./dist/index.js";
const library = await initialize();
try {
  console.log(library.nextId(41n)); // 42n
  console.log(library.tick());      // 1
} finally {
  library._util.stop();
}
```

Importing the entry point does not start Suss. Each call to `initialize`
creates an isolated instance. Supply a typed import object for a world with
imports. The generated `Root` and `ImportObject` types describe the world.
Import keys preserve interface versions. For example,
[the asynchronous project](../../tests/browser/package/async/deps.sus)
requires `suss:browser-fixture/host@1.0.0`. A missing interface or the wrong
version fails before initialization. Its [typed host](../../tests/browser/package/async/consumer.ts)
implements an asynchronous WIT function with a Promise. WIT selects async
dispatch for explicit freestanding function mappings in CLI flags and project
files. Rust callers using `AotOptions` keep separate `imports` and
`async_imports` unless they select `infer_async_imports`. The adapter delivers
completion events through the compiled Suss callback driver. This path
requires neither JSPI nor an ambient WASI implementation.

The direct loader reads the core modules, instantiation order and canonical
operations in Suss's compiled output. It supports freestanding exports, root
function and interface imports, scalars, Unicode strings and byte lists.
Use `Uint8Array` for byte lists. Parameter lists must fit the canonical flat
limit of 16 slots (4 for async imports). Strings and byte lists take two slots.
The compiler diagnoses other shapes, including resource handles, public
future and stream types, composite records and interface exports. The loader
does not accept arbitrary third-party components. A rejected host Promise
is a provider fault and invalidates the instance. Use a fresh instance after
a trap. Synchronous host imports cannot reenter the guest. Calls may
overlap while an asynchronous export is suspended. The export name `then`
is reserved to prevent Promise resolution from invoking it. Calling `_util.stop()` prevents further calls and rejects pending work.

In particular, JS callers pass 64-bit integers as `bigint`. The public entry
point checks the manifest against the built-in version, runtime ABI, compiler
and module identities. Each fetched module is checked against its SHA-256
before compilation. Redeploy the complete directory if any identity differs.
These checks detect mixed builds. Use a trusted origin for the loader and
its dependencies.

## Optional Jco packaging

The native compiler and the generated loader have no Jco dependency.
To integrate with an existing component toolchain, emit the ordinary
component and use [Jco instantiation mode](https://bytecodealliance.github.io/jco/transpiling.html).
With the repository's full npm install, run from the repository root

```sh
(cd tests/browser/package && suss compile -n counter -w world.wit -o dist/library.wasm)
npx --no-install jco transpile tests/browser/package/dist/library.wasm \
  --instantiation async --bindgen-enable-wasm-exnref -o tests/browser/package/dist/optional
```

Use Jco's generated `instantiate` API as in the [interoperability
test](../../tests/browser/jco.test.mjs). That test compares the source
component digest with the direct package and executes the same synchronous
library through Jco. The direct loader's manifest, initialization checks
and capability API belong to the Suss package.

## Test the package

```sh
cargo build --locked --profile test -p suss-cli --bin suss
npm ci --ignore-scripts --omit=optional
npx playwright install --with-deps chromium firefox webkit
npm run test:browser-direct

# Include the optional Jco interoperability check.
npm ci --ignore-scripts
npm run test:browser-package
```

The suite uses the test-profile binary under `target/debug` or
`CARGO_TARGET_DIR/debug`. Set `SUSS_CLI` for a specific executable.
`SUSS_BROWSERS=chromium` selects a single engine during development.
`SUSS_CHROMIUM` selects a local Chromium executable. The package suite
also exercises standalone Jco CLI transpilation of the same component,
with `--instantiation async --bindgen-enable-wasm-exnref`.
