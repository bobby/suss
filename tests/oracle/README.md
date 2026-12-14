# Development oracles

JVM Clojure 1.12.6 supplies observable language results. The
[manifest](manifest.json) identifies source cases, optional preludes and
the Rust tests that exercise the compiled implementation. Run these
commands from the repository root.

```sh
python3 scripts/oracle.py --check
python3 scripts/oracle.py record expression-effects lazy-execution realization syntax-quote
```

The check validates the recorded corpus without a JVM. Recording uses the
Clojure CLI. Each expected result is the printed JVM value, UTF-16 units
for an unpaired surrogate, or an exception observation. A Suss-specific
probe supplies its own expected value and reason. Known differences point
to issues. The comparison rejects unexpected passes as well as failures.

The expression corpus includes exact integer arithmetic, evaluation order,
Unicode and exceptions. The native artifact tests decode non-Throwable
payloads, cleanup effects and fuel traps independently. The vendored
Clojure test suite has a separate harness in
[clojure_test_suite.py](../../scripts/clojure_test_suite.py).

## Portable compiler bootstrap

Run `python3 scripts/oracle.py record portable` for JVM Clojure observations
and `cargo test --locked -p suss-compile --test pipeline -- portable_pipeline:: --test-threads=2`
to execute the compiled fragments. Each case gets an independent runtime
instance. Bootstrap-only cases include an explicit Suss expectation and reason.
See the [compiler contract](../../docs/runtime/portable-pipeline.md).

## Primitive numeric helper matrix

`python3 scripts/oracle.py record numeric` records 1,034 binary64 patterns
on JVM Clojure with JDK 21. The input IDs encode all 64 bits, including
signed zero and NaN payloads. The runtime ABI test checks the corresponding
signed long in each JVM expression, compares the Wasm formatter against
`Double.toString`, parses the result and checks the numeric round trip.
All NaNs print as `NaN`. Ordinary tests need no JVM.
See [numeric build provenance](../../runtime/numeric/README.md).

## Public `reduce-kv` fallback

`scripts/oracle.py` records the five-case corpus on JVM Clojure with the
prelude `preludes/reduce-kv-fallback.cljc`, and `portable_reduce_kv_fallback`
compares Suss against it. The cases exercise the fallback for a map type without
its own kv-reduce, using real map entries. They cover dispatch, empty input, reduced stopping,
throws and left-to-right operand effects, and ordered normal callback traces.
This bounded lane does not invoke the broader reduction suite or establish
complete `reduce-kv` compatibility. The implementation PR links #244 and records
partial roadmap progress with `Refs #19` and `Refs #242`.
