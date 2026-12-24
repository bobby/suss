# Relay · Request explorer

Investigate a synthetic checkout incident, or inspect a local trace. Relay
has two [browser packages](../../docs/runtime/browser.md). The application
uses a scoped host. The library has no imports. Both use the same
[Suss model](src/trace/model.sus) to parse requests, select rows, order
them and compute nearest-rank percentiles.

## Build and run

From a recursive checkout with the [repository prerequisites](../../README.md)
and Python 3, run these commands at the repository root.

```sh
cargo build --locked --profile test -p suss-cli --bin suss
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
cd examples/browser
suss compile
python3 -m http.server 8080 --bind 127.0.0.1 --directory site
```

For a [size-optimized build](../../docs/runtime/browser.md#production-builds)
with Binaryen 133 or later, run `suss compile --world :app --opt-level Os`
from this directory. This rebuilds only the application. If deeply nested
source paths exhaust the default compilation budget, add
`--compile-fuel 20000000` to the compile command. This raises the Macro
session allowance for that build without changing guest execution limits.

Open [Relay](http://127.0.0.1:8080/). Keep the WIT dependency symlink
intact when checking out the repository. The two outputs are `site/app`
and `site/library`. The page loads just the application. Deployment requires
a secure origin or localhost and the generated assets, including notices.
The static site uses no external service, build server, Java or Jco.

1. Select **checkout** and **Errors**. Nine requests failed. With slowest
   first, the selected request at 14:28:40 took 1,842 ms and returned HTTP 503.
2. Select any row to inspect its trace ID. The chart shows peak latency
   within up to 32 consecutive groups of matching requests in arrival order.
   Each bar's color follows the request that set that peak.
3. Choose **Replay sample** to fetch the capture again. Playback adds
   four requests every 250 ms after the download. Pause, resume or stop
   playback, and change the filters while it runs.
4. Choose **Open TSV** to replace the sample with a local file. The browser
   reads the explicitly selected file in memory and passes its text to the
   typed `inspect` export. It never uploads the file.

Use UTF-8 with tab-separated fields and no header. Each row has time
(`HH:MM:SS`), service, route beginning with `/`, HTTP status (100–599),
integer milliseconds (0–3,600,000) and a text trace ID. Use arrival order.
Empty lines are ignored and malformed rows counted. Errors are responses
with status 400 or greater. IDs preserve leading zeroes and values beyond
JavaScript's safe integer range. The file picker caps input at 256 KiB.
Parsing and sorting run on the UI thread, so use small captures.

## Library consumer

The [TypeScript consumer](consumer.ts) imports the
[standalone world](library.wit). Each initializer owns its capture.
`ingest` replaces it and returns the malformed row count. Pass an empty
string to select all services or all outcomes. Outcome filters also accept
`"error"` and `"ok"`. Rank is clamped to 1–100. An empty selection returns
zero for latency and an empty string for the slowest ID. Use `matching`
to distinguish it from a zero-duration request.

For a browser-free calculation, build that same library as a component and
call its stateless p95 export with Wasmtime. In `examples/browser` run

```sh
mkdir -p target
suss compile --src src -n trace.library -w library.wit -o target/library.wasm
suss run target/library.wasm --invoke trace-p95 -- "$(cat site/sample.tsv)"
```

The sample returns `935`. To type-check and execute the consumer, run
`npm run test:browser-examples` at the repository root after installing
the [browser test prerequisites](../../docs/runtime/browser.md#test-the-package).
The suite rebuilds from source, checks Wasmtime against the browsers,
opens a local file, exercises paging, filters, cancellation and retry,
and verifies mobile width.

See the [matched ClojureScript experiment](../../experiments/runtime-comparison/browser.md)
for browser requirements, size, load time and filtering measurements.
