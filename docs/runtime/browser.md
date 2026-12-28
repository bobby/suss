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
{:paths ["src"]
 :suss/worlds {:counter {:namespace counter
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

A named `:suss/builds` entry with `:target :browser` can declare its imports with
`:host-imports ["name"]`, using interface names such as
`suss:browser-fixture/host@1.0.0`. The compiler then rejects any import missing
from the list. Add `:required-imports` to assert that some of them survive
compilation. The package still receives them all from `initialize`. Browser
builds cannot link `:providers`, including with `--target browser`.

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
is reserved to prevent Promise resolution from invoking it. An uncaught Suss exception stops the instance and reaches JavaScript as a `WebAssembly.Exception`. Pass it to `_util.message(error)` for its message. A failed async export traps instead and its message is lost ([#913](https://github.com/bobby/suss/issues/913)). `initialize` rejects with an `Error` containing that message if the program fails while loading. Calling `_util.stop()` prevents further calls and rejects pending work.

In particular, JS callers pass 64-bit integers as `bigint`. The public entry
point checks the manifest against the built-in version, runtime ABI, compiler
and module identities. Each fetched module is checked against its SHA-256
before compilation. Redeploy the complete directory if any identity differs.
These checks detect mixed builds. Use a trusted origin for the loader and
its dependencies.

## Deployment and reuse

Publish the fingerprinted files before the manifest and switch the entry
point last, ideally by deploying the directory atomically. Serve
`core-<sha256>.wasm`, `bindings-<package-id>.js` and `cache-<sha256>.js` with
`Cache-Control: public, max-age=31536000, immutable` for public packages.
The package ID covers the binding source and the complete manifest.
The cache helper ID hashes its source template before embedding that ID.
Revalidate `index.js`, `host.js` and `suss-package.json` with
`Cache-Control: no-cache`. Retain older fingerprinted files while clients
can still request them. Build into a clean staging directory to exclude
obsolete assets. A page holding a stale entry point must reload after an
upgrade. JavaScript module imports are cached by URL within a page.

Concurrent initializations share pending verification. Each subsequent
initialization revalidates the manifest, even on a warm cache. A page can
reuse verified compiled modules from the same package directory across
application edits with matching compiler, runtime and tool identities.
Concurrent starts share all requests that are still in flight. After they
settle the cache evicts least recently used entries beyond 128 modules or 32 MiB
of Wasm source. This bounds retained entries, independent of native code
size or live instances. Failed loads can be retried. Every initialization
still creates its own memory, guest state and scheduler. Supply a fresh
host for each instance to isolate its grants and cleanup. Navigation starts
a new module cache and can still reuse immutable HTTP responses.

## Runtime selection

Each browser world ships the portion of compiled core selected by its
[WIT mappings and initialization dependencies](compiled-aot-source-preparation.md#runtime-reachability).
This runs before optional Binaryen optimization. A fresh build spends time
lowering and verifying the selected image. An unchanged build can reuse it.
To compare with the full bootstrap, run these commands in `tests/browser/package`.

```sh
SUSS_AOT_CORE=full suss compile --target browser -n counter -o full/
SUSS_AOT_CORE=pruned suss compile --target browser -n counter -o small/
```

## Optional Jco packaging

The native compiler and the generated loader have no Jco dependency.
To integrate with an existing component toolchain, emit the ordinary
component and use [Jco instantiation mode](https://bytecodealliance.github.io/jco/transpiling.html).
With the repository's full npm install, run from the repository root

```sh
(cd tests/browser/package && SUSS_AOT_CORE=pruned suss compile -n counter -w world.wit -o dist/library.wasm)
npx --no-install jco transpile tests/browser/package/dist/library.wasm \
  --instantiation async --bindgen-enable-wasm-exnref -o tests/browser/package/dist/optional
```

Use Jco's generated `instantiate` API as in the [interoperability
test](../../tests/browser/jco.test.mjs). That test compares the source
component digest with the direct package and executes the same synchronous
library through Jco. The direct loader's manifest, initialization checks
and capability API belong to the Suss package.

## Production builds

Install Binaryen 133 or later with `wasm-opt` and `wasm-merge` together
on PATH, or point `SUSS_WASM_OPT` to that installation’s `wasm-opt`. For
a size-optimized Relay package, run the following from the repository root.

```sh
cd examples/browser
suss compile --world :app --opt-level Os
```

A project world can also set `:optimize :Os`. The CLI accepts `O2` and
`O3` as well. Use `--no-optimize` to override a project setting. Default
builds require no Binaryen installation.

Worlds with host mappings, resource bindings or async exports use per-module
optimization by default. To link the application fragments and their ordered
loader before optimization, run `suss compile --world :app --opt-level Os
--merge-sources` in the Relay project. The equivalent world setting is
`:optimize {:level :Os :merge-sources true}`. The flag implies optimization.
It requires an imported or async browser world with ordered initialization.
Omit it to retain the individual fragments, for example when changing a
small part of a large app frequently.

Core, binding cells, canonical memory, resources, codecs and callbacks
remain separate. Both strategies reject `--closed-world`. The compiler checks
the optimized interfaces and validates the component before publication.
Ordinary synchronous import-free libraries retain merged optimization.
The `optimization` field in an optimized `suss-package.json` identifies
the strategy, Binaryen versions, level and closed-world setting. Deploy
the complete directory, including declarations and license files. See
[ADR-0005](../adr/0005-binaryen.md) for the tradeoffs.

## Test the package

```sh
cargo build --locked --profile test -p suss-cli --bin suss
npm ci --ignore-scripts --omit=optional
npx playwright install --with-deps chromium firefox webkit
npm run test:browser-direct

# Include the optional Jco interoperability check.
npm ci --ignore-scripts
npm run test:browser-package

# With Binaryen installed, repeat direct browser and lifecycle coverage.
SUSS_BROWSER_OPT_LEVEL=Os node --test --test-concurrency=1 tests/browser/{bridge,examples,package}.test.mjs
```

The suite uses the test-profile binary under `target/debug` or
`CARGO_TARGET_DIR/debug`. Set `SUSS_CLI` for a specific executable.
`SUSS_BROWSERS=chromium` selects a single engine during development.
`SUSS_CHROMIUM` selects a local Chromium executable. The package suite
also exercises standalone Jco CLI transpilation of the same component,
with `--instantiation async --bindgen-enable-wasm-exnref`.

## Browser host capabilities

Use the [browser interfaces](../../runtime/browser/browser.wit) in a
`wit/deps/` directory. Import the interfaces the application uses in its
[world](../../tests/browser/bridge/wit/app.wit). Map their functions to
qualified source vars in [deps.sus](../../tests/browser/bridge/deps.sus).
The compiler resolves `wasi:clocks/monotonic-clock@0.3.1` from the pinned
release. The browser host reports a one-millisecond tick for monotonic marks.
Browser scheduling and privacy settings may delay waits or reduce precision. Filesystem and socket interfaces are
unsupported browser capabilities.

To grant access to the [bridge example](../../tests/browser/bridge/app.sus),
create one host per instance. For installed packages, use the exported
`./host.js` subpath. Only grant elements the guest may read and
replace with plain text. Use a fresh host when remounting.

```js
import { initialize } from "./pkg/index.js";
import { createBrowserHost } from "./pkg/host.js";

const host = createBrowserHost({
  elements: {
    start: document.querySelector("button"),
    field: document.querySelector("input"),
    status: document.querySelector("output")
  },
  requests: { data: "/events" },
  log: message => console.log(message),
  timers: true
});
const app = await initialize(host.imports);
try {
  const [label, text] = await Promise.all([app.listen(), app.load("data")]);
  console.log(label, text);
} finally {
  app._util.stop();
}
```

- A subscription uses an instance-local handle. `next` returns the granted
  element's value on click, input or change. A closed subscription returns
  None. The queue holds the most recent 32 events by default. Override
  `eventLimit` to change the bound. Only one read may wait per subscription.
- Requests are GETs to named HTTP(S) URLs. Credentials are omitted, redirects
  fail and normal browser origin policy applies. The first pull starts the
  request. Each subsequent pull returns the next decoded UTF-8 chunk.
  EOF is Ok(None). HTTP, read and cancellation errors are ordinary Err
  values. Close the handle in a source `finally` when leaving early.
- Explicitly closing a handle releases the listener or aborts the request.
  Stopping an instance rejects pending calls with `AbortError` and disposes
  the host. An initialization failure during guest startup releases acquired
  listeners and requests. A rejected provider Promise invalidates the instance and rejects
  outstanding calls. Use a WIT result for recoverable failures.
- Custom async providers receive an additional `AbortSignal` after the WIT
  arguments. A provider can use it to release work on cancellation. Async
  import results can include options and tagged results. Use `undefined` for
  None and `{tag: "ok", val: ...}` or `{tag: "err", val: ...}` for results.
  Directly nested options are unsupported.

Run `npm run test:browser-bridge` with the same prerequisites as the direct
suite. The test uses a local HTTP server and checks the connection closes
when the consumer stops reading.

## Supported test profile

Use a browser with WasmGC, typed function references, tail calls, Wasm
exceptions, bigint, UTF-16 decoding, well-formed string checks and Web
Crypto on a secure origin. The request host also uses Fetch, streaming
decoders and AbortController. Browser CI installs the three engines selected
by the Playwright lockfile. Run `npm run test:browser` after the full install.
The runner prints actual engine versions, including a locally selected
Chromium binary, and fails if any selected browser cannot launch.

The locally tested profile on Linux x86-64 is Chromium 154.0.8037.97,
Firefox 162.0.1 and Playwright WebKit 27.2. These versions identify known
test configurations. Older releases, shipping Safari and mobile OS builds
remain unassessed. A narrow viewport test covers layout only.

[Relay](../../examples/browser/README.md) demonstrates the two deployment
modes with shared analysis code. Its
[comparison with ClojureScript](../../experiments/runtime-comparison/browser.md)
uses the same capture and measures startup and DOM update costs separately.

## Editing a named build

Use `suss -Srepro watch --build app` with a named `:suss/builds` entry in
`deps.edn`. Add `--repl` for a persistent terminal session. The watcher polls
the selected compiler's observed files and lookup probes, project layers,
contract and provider inputs every 750 ms. It retains the compiled component
in memory. Each rebuild reports whether it compiled, reused or linked the
application:

| Edit | Result |
| --- | --- |
| provider component | reuse the compiled application, link again |
| source, macro, WIT, entry function or export | compile and link |
| another build's source, the output or an unrelated file | nothing |

A build that fails to compile or link, or whose input is removed, leaves the
previous output in place. The watcher waits for the missing file too,
including the manifest or directory of a local library.
With `--repl`, Ctrl-C interrupts the REPL and watching continues. `:quit`
ends both. Keep output and cache
directories separate from input trees. Restart to select another build,
change CLI options or pick up new environment variables. Terminal sessions
keep their own definitions. Explicitly reload code there, and restart the
session when changing the provider graph.

For a self-contained browser build run `suss -Srepro dev --build app`.
Open the printed loopback URL. Supply `--port 8080` for a fixed port.
The server exposes versioned package files, diagnostics and export locations
to local clients. It never serves the working directory. The page accepts
export calls such as `(answer)` or `(add 20, 22)` with JSON arguments and
JavaScript export names. Use `await sussCall("nextId", 1n)` in the browser
console for BigInt. Use `--repl` for general Suss evaluation in the terminal.
The browser console calls the running instance's exports only; evaluation in
the page is tracked in [#916](https://github.com/bobby/suss/issues/916). Unresolved
host capabilities require a custom host page. The development server grants
none and refuses to publish that build.

The page initializes a replacement before switching. On success it dispatches
`suss:before-reload` on window, stops the old instance and its tasks, switches
instances and dispatches `suss:after-reload`. Event detail is the respective
generation number. Remove application listeners in the first hook and install
them in the second. Browser page state survives compatible swaps. Guest
state and handles belong to a single instance. A changed binding signature
triggers a full page reload. When moving to a custom host, restart the page
with the required capabilities. Build and call errors appear in the page. A
Suss exception shows its message and the location of the called export, then
needs a page reload or an edit to start another instance. A failed async
export shows only a WebAssembly trap. A program that
fails while loading is tried once per build. The page reloads when the
server restarts.
For explicitly mapped exports the development wrappers have source maps
to selected top-level declarations. Macro-generated definitions and internal
Wasm instructions have no inferred mappings.
