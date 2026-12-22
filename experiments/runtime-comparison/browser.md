# Relay on Suss and ClojureScript

[Relay](../../examples/browser/README.md) uses the same trace parser, filters,
sorting, statistics, chart buckets, table, pagination and detail rendering in
both builds. The experiment copies `trace/model.sus` and `trace/screen.sus`
unchanged to `.cljs` files. Both versions serve the same HTML, CSS, DOM
presentation code and 96-request capture. The Suss app calls typed WIT
imports through the direct loader. The [ClojureScript adapter](browser/relay/browser.cljs)
uses DOM events, Fetch, Promises, AbortController and timers directly.

## Results

Measured on Linux x86-64 (Intel i7-1165G7) with Node 26.8.2, JDK 21,
Clojure CLI 1.12.6.1673, ClojureScript 1.12.145, and the test-profile Suss
compiler. Suss uses default component compilation without Binaryen. ClojureScript
uses Closure advanced optimization. Neither build includes development tooling
in the served application.

| Headless engine | Ready, Suss | Ready, CLJS | Filter median / p95, Suss | Filter median / p95, CLJS |
| --- | ---: | ---: | ---: | ---: |
| Chromium 154.0.8037.97 | 1,777 ms | 91 ms | 1.4 / 2.3 ms | 0.6 / 1.0 ms |
| Firefox 162.0.1 | 1,282 ms | 88 ms | 2 / 3 ms | 1 / 2 ms |
| Playwright WebKit 27.2 | 335 ms | 78 ms | 2 / 3 ms | 1 / 2 ms |

All three ran both applications. WebKit here is the Linux Playwright build.
Shipping Safari, mobile browsers and older versions are unassessed. The
largest measured difference was startup. On this small capture, both apps
updated the filtered DOM in a few milliseconds. The browser clock can have
millisecond resolution, so small differences need a larger workload to interpret.

| Served assets | Files | Raw bytes | gzip bytes | Brotli bytes |
| --- | ---: | ---: | ---: | ---: |
| Suss app | 62 | 5,879,215 | 1,479,463 | 963,603 |
| Of which core Wasm | 54 | 5,818,697 | 1,459,835 | 946,917 |
| ClojureScript app | 5 | 146,481 | 34,177 | 28,574 |
| Shared data, additional | 1 | 5,238 | 783 | 580 |

The count includes the HTML, CSS and all distinct runtime assets requested
during the run. Compression totals apply gzip level 9 or Node's default Brotli
individually to those files. Local HTTP timing uses uncompressed assets.
The table excludes unrequested declarations, notices, source maps, the
standalone library, cache metadata, headers and transport overhead.

A fresh project build took 21.31 s for Suss and 11.42 s for ClojureScript.
Repeating the unchanged build took 0.08 s and 10.32 s respectively. These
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

The program builds both apps in a temporary directory. For each engine it
alternates build order over five fresh browser contexts per app, reusing
the browser process. Ready time measures navigation start to the first DOM
observation of the ready flag, after the initial view and controls are set.
The driver verifies the count, errors, p95 and selected ID. It alternates
checkout and all services for 24 changes per context, discards four warmups,
and checks the visible counts each time. Filter timing starts before dispatch
and ends at the DOM mutation notification after rendering. It excludes paint.
The reported filter median and nearest-rank p95 use 100 observations per
engine and build.
