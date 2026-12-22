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
its output. Ordinary worlds keep producing component files. The CLI option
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
In particular, JS callers pass 64-bit integers as `bigint`. The public entry
point checks the manifest against the built-in version, runtime ABI, compiler
and module identities. Each fetched module is checked against its SHA-256
before compilation. Redeploy the complete directory if any identity differs.
These checks detect mixed builds. Use a trusted origin for the loader and
its dependencies.

## Test the package

```sh
cargo build --locked --profile test -p suss-cli --bin suss
npm ci --ignore-scripts
npx playwright install --with-deps chromium firefox webkit
npm run test:browser-package
```

The suite uses the test-profile binary under `target/debug` or
`CARGO_TARGET_DIR/debug`. Set `SUSS_CLI` for a specific executable.
`SUSS_BROWSERS=chromium` selects a single engine during development.
`SUSS_CHROMIUM` selects a local Chromium executable. The package suite
also exercises standalone Jco CLI transpilation of the same component,
with `--instantiation async --bindgen-enable-wasm-exnref`.
