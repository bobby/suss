# Relay on Suss and ClojureScript

[Relay](../../examples/browser/README.md) uses the same trace parser, filters,
sorting, statistics, chart buckets, table, pagination and detail rendering in
both builds. The experiment copies `trace/model.sus` and `trace/screen.sus`
unchanged to `.cljs` files. Both versions serve the same HTML, CSS, DOM
presentation code and 96-request capture. The Suss app calls typed WIT
imports through the direct loader. The [ClojureScript adapter](browser/relay/browser.cljs)
uses DOM events, Fetch, Promises, AbortController and timers directly.

## Historical results before local reuse

Measured on Linux x86-64 (Intel i7-1165G7) with Node 26.8.2, JDK 21,
Clojure CLI 1.12.6.1673, ClojureScript 1.12.145, and the test-profile Suss
compiler. Suss uses default component compilation without Binaryen. ClojureScript
uses Closure advanced optimization. Neither build includes development tooling
in the served application.

| Headless engine | Ready, Suss | Ready, CLJS | Filter median / p95, Suss | Filter median / p95, CLJS |
| --- | ---: | ---: | ---: | ---: |
| Chromium 154.0.8037.97 | 1,763 ms | 89 ms | 1.4 / 2.0 ms | 0.6 / 1.2 ms |
| Firefox 162.0.1 | 1,257 ms | 88 ms | 2 / 4 ms | 1 / 2 ms |
| Playwright WebKit 27.2 | 325 ms | 81 ms | 2 / 3 ms | 1 / 1 ms |

All three ran both applications. WebKit here is the Linux Playwright build.
Shipping Safari, mobile browsers and older versions are unassessed. The
largest measured difference was startup. On this small capture, both apps
updated the filtered DOM in a few milliseconds. The browser clock can have
millisecond resolution, so small differences need a larger workload to interpret.

| Served assets | Files | Raw bytes | gzip bytes | Brotli bytes |
| --- | ---: | ---: | ---: | ---: |
| Suss app | 62 | 5,886,274 | 1,480,717 | 964,444 |
| Of which core Wasm | 54 | 5,825,112 | 1,460,912 | 947,614 |
| ClojureScript app | 5 | 147,115 | 34,397 | 28,775 |
| Shared data, additional | 1 | 5,238 | 783 | 580 |

The count includes the HTML, CSS and all distinct runtime assets requested
during the run. Compression totals apply gzip level 9 or Node's default Brotli
individually to those files. Local HTTP timing uses uncompressed assets.
The table excludes unrequested declarations, notices, source maps, the
standalone library, cache metadata, headers and transport overhead.

A fresh project build took 22.19 s for Suss and 11.79 s for ClojureScript.
Repeating the unchanged build took 0.07 s and 10.36 s respectively. These
are single observations including process startup, with dependencies already
installed and a fresh project output and Suss build directory. The repeat
measures whole-build reuse. It cannot predict edit/rebuild latency.

## Browser capabilities

| Capability | Suss direct browser package | ClojureScript comparison |
| --- | --- | --- |
| Runtime | WebAssembly GC, typed functions, tail calls and exceptions, secure context for asset digests | Advanced-compiled JavaScript |
| Element access | Explicit grants, plain text and typed chart/table imports | Browser DOM APIs |
| Requests | Granted HTTP(S) URLs, GET, UTF-8 pulls, abort and typed failures | Fetch, full response text, AbortController and Promise failures |
| Events and time | Bounded subscriptions, WASI 0.3.1 monotonic waits | Event listeners and timers |
| Local capture | Explicit file picker, file text passed to a typed export | Same picker and text passed to a function |

The comparison exercises the intersection used by Relay. It does not establish
general Web API coverage, memory parity or a throughput limit. In particular
the startup measurement includes fetching, compilation, instantiation, data
ingestion and rendering. It cannot attribute the entire difference to any
one stage.

## Reproduce

Install the [browser prerequisites](../../docs/runtime/browser.md#test-the-package)
and the development Clojure CLI and JDK. From the repository root run

```sh
node experiments/runtime-comparison/browser.mjs
```

The program builds Relay and the three-export counter in clean temporary
directories with default Suss, Binaryen `Os` and `O3`, and builds Relay with
advanced ClojureScript. Set `SUSS_OPT_LEVELS=Os` for the size comparison or
`SUSS_OPT_LEVELS=Os,O2,O3` for all levels. Set `SUSS_CLI` to compare a saved
compiler. The harness revision identifies the fixtures and runner. Each
Suss build reports the compiler source identity and component digest.
Clean and unchanged build times are one invocation each, including process
startup with dependencies already installed. Unsupported optimization modes
are reported explicitly. Missing engines, incomplete samples, unexpected
build errors and wrong results fail the run. Engines excluded via
`SUSS_BROWSERS` are marked as omitted.

### Reading the output

* The runner rotates variant order over five fresh browser contexts per
  variant and engine, reusing the browser process. Each context repeats the
  navigation once. Repeat loads use the same local HTTP server and ordinary
  browser cache policy. Neither load simulates a network or resets OS caches.
  Responses are uncompressed.
* Relay readiness runs from navigation start through the DOM ready flag after
  data ingestion, rendering and control setup. Counter time starts at dynamic
  import on an empty page and includes initialization and three checked calls
  exercising state, Unicode and a 64-bit integer.
* Each Relay load alternates checkout and all services for 24 changes,
  discarding four warmups. The runner verifies count, errors, p95 and selected
  ID. Filter latency starts before dispatch and ends at DOM mutation
  notification after rendering, excluding paint. Each navigation class gives
  100 hot samples per engine and build. Summaries use median, nearest-rank p95
  and range. A zero CLJS median makes the ratio indeterminate.
* Five separate instrumented loads per Suss Relay build measure elapsed spans
  from the first start to the last finish for Wasm fetch through body read,
  SHA-256 verification and compilation. These overlap. `loadMs` covers all
  three together. `instanceMs` sums synchronous instance construction.
  `coreMs` sums calls through the core evaluator import when independently
  observable. It can be nested in other intervals. `postInstanceMs` runs from
  the last construction through readiness, including application data and
  setup. `renderMs` measures the first full view from the count write through
  the final detail timestamp write, including intervening computation.
  Instrumentation changes JS boundary costs. Use uninstrumented readiness for
  comparisons.
* Request counts include repeated responses and the shared sample, excluding
  the blank harness and favicon. Byte totals count each requested URL once
  with per-file gzip level 9 and Node default Brotli. The Wasm group counts
  modules. The package total includes JS, manifests, HTML and CSS as requested,
  excluding the separately reported sample. Keep notices and declarations in
  the distributed package even though the browser does not request them.
* The proposed budgets are 200,000 Brotli bytes for Relay, 75,000 for the
  counter, 200 ms median Relay readiness and twice the matched CLJS filter
  median per engine. These are diagnostic comparisons outside correctness CI.

### Comparing browser link strategies

Set `SUSS_COMPARE_LINK=1 SUSS_OPT_LEVELS=Os` when running the harness to
include both the per-module and linked Relay packages. Each build is also
repeated with a single change to the loaded-request log message. The
`-edit` variants use the same model and assertions. Reports include the
changed build time and count and raw size of Wasm modules whose digests
were absent before the edit. Diagnostic import and export counts sum core
module entries at instantiation. First filter latency is reported separately
from the warm sample.

### Package reuse

Set `SUSS_CACHE_PROBE=1` for five additional sequences per Suss Relay build.
Each sequence initializes the package on a blank page, stops it, initializes
it again on that page and then initializes on a new navigation in the same
browser context. Each call gets fresh host grants. The timer includes dynamic
imports and initialization, ending before stop. No sample or UI is loaded.
The server counts actual requests and uncompressed body bytes, excluding HTTP
headers. It serves immutable fingerprinted assets for one year and revalidates
mutable paths without validators. The probe counts JS calls to
`WebAssembly.compile`. Engines may internally reuse machine code on navigation.
These timings are separate from application readiness.

### Cold startup phases

The instrumented run uses Resource Timing to measure downloads of the
manifest, binding module and sample. The source initializer wraps the
driver's ordered loader import, including linked sources when enabled.
Subscription time spans the first through last of the 15 control listeners.
Ingestion spans the sample fetch through the filename write immediately
after parsing. Preparation runs from that write through the first count
update. Durations may overlap. A resource or initializer that cannot be
observed separately is reported as such.

Set `SUSS_BROWSER_DELAY_MS=25` to add a fixed server wait before each
response in the application comparison. Report this result separately from
the default localhost run. The wait models request sensitivity only. It
does not simulate throughput, connection setup, loss or CPU throttling.
The package reuse probe uses its own server with no added delay.

### Large interactions

Set `SUSS_INTERACTIONS=1` to run an additional 1,536-row comparison.
It loads 16 copies of the same capture through the file picker, suffixing
later IDs to make ties observable. Each filter change checks the count,
errors, nearest-rank p95 and first selected ID. The first four of 24
changes warm up the model. A separate pass times the view from the count
write to the final detail timestamp, including chart computation and
guest-to-host calls. Neither interval includes paint.

The harness also builds [the same probe source](phases.sus) for Suss and
advanced ClojureScript separately from the application. This leaves probe
code out of the size and startup results. Inputs and ascending order are
prepared before timing. Each operation returns a checked scalar. During
four warmups short operations increase their batch size up to 16,384 calls,
then report per-call ms over 20 batches. Count includes public call overhead,
dispatch and capture access. Compare row selection with passing through all
rows, row sorting with numeric sorting, and summing latency fields with
summing the extracted integers. These are comparative controls. They cannot
isolate a single instruction or separate engine code generation from runtime
cost. A zero median is below timer resolution.
