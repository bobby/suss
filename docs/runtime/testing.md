# Running application tests

Put shared tests below `src` in the working directory. For example, save
the following as `src/example/arithmetic_test.cljc`.

```clojure
(ns example.arithmetic-test
  (:require [clojure.test :refer [deftest is testing]]))

(deftest arithmetic
  (testing "addition"
    (is (= 3 (+ 1 2)) "one plus two")))
```

Save the runner as `tests.cljc` beside `src`.

```clojure
(ns example.runner
  (:require [clojure.test :as t]
            [example.arithmetic-test]))

(let [summary (t/run-tests 'example.arithmetic-test)]
  (when (or (zero? (:test summary)) (not (t/successful? summary)))
    (throw (ex-info "Tests failed or no tests ran" summary))))
```

```sh
suss tests.cljc
```

The runner decides when to fail. The CLI exits with status 1 on the uncaught
exception. `run-tests` itself returns a summary with `:type :summary` and
counts for `:test`, `:pass`, `:fail` and `:error`. The expansion of the tests
and their dependencies counts against the compilation limit, which
`--compile-fuel` raises. Neither a script nor `suss test` limits how long tests
run. Set such a limit with `--fuel`. It does not bound memory.

Use a literal require with an alias, a `:refer` list or `:refer :all`.
The compiler imports the library's macros in the isolated macro store. It adds
the functions when a macro uses a library that contains tests. Those tests
don't run there. An ordinary application need not import any test code. The private
vendored-suite observation harness is absent from this library.

## Discovery and reporting

The native script runner and REPL discover tests in loaded namespaces
through Var metadata and `ns-interns`. They do not scan a classpath.
Load the namespaces before calling the runner. An unfiltered
`(run-all-tests)` inspects every loaded namespace, including core. Select just
your test namespaces with a regex to avoid this work. A namespace can supply a
zero-argument `test-ns-hook` for explicit ordering or selection. A pure
component lacks the native namespace-inspection capability.

Fixtures wrap a thunk. Use `try` with `finally` for cleanup. The first
fixture registered in one call runs outermost. A later call replaces that
namespace's fixtures of the same kind. Bind `report` to intercept all events or define individual methods.
A report method can inspect events
and the current dynamic bindings. A replacement for a pass, fail or error
method must call `inc-report-counter` to keep counts.

## JVM Clojure 1.12.6 public names

These are the supported call shapes from the 39-name `clojure.test`
namespace.

| Public names | Call shape or binding |
| --- | --- |
| `deftest`, `deftest-`, `set-test` | `[name & body]` on a named Var. The first two define a public or private test. |
| `with-test` | `[definition & body]` for a definition returning its Var |
| `is` | `[form]` or `[form message]`. Messages are evaluated after the assertion. |
| `are` | `[argv expr & args]` with one complete group per assertion |
| `testing` | `[label & body]` with nested contexts |
| `use-fixtures` | `[kind & fixtures]` for `:once` and `:each` |
| `compose-fixtures`, `join-fixtures` | `[outer inner]` and `[fixtures]` |
| `run-tests`, `run-all-tests` | Current namespace or explicitly supplied namespaces. All loaded namespaces or a full-match regex. |
| `run-test`, `run-test-var` | A test symbol for the macro or a single Var for the function |
| `test-ns`, `test-all-vars` | One loaded namespace |
| `test-var`, `test-vars` | A Var without fixtures or a collection of Vars with fixtures |
| `successful?` | `[summary]`. True for zero errors and failures, including zero tests. |
| `report`, `do-report` | `[event]` with multimethod dispatch on `:type` |
| `inc-report-counter` | `[counter-key]` |
| `testing-vars-str`, `testing-contexts-str` | An event map or no arguments, respectively. Diagnostics use test names and labels. |
| `with-test-out` | `[& body]` writing to the bound test writer |
| `*test-out*`, `*testing-vars*`, `*testing-contexts*` | Dynamic writer, running tests and nested labels |
| `*initial-report-counters*`, `*report-counters*` | Initial counter map and per-run counter ref |

Inside `is`, use `(thrown? clojure.lang.ExceptionInfo ...)` or
`(thrown-with-msg? clojure.lang.ExceptionInfo #"pattern" ...)` for an
`ex-info` value. Suss also accepts `ExceptionInfo` and `suss.core/ExceptionInfo`.
`Throwable` and `Exception` (including `java.lang` spellings) use the portable
catch-all, as does `:default`. They cannot distinguish JVM exception classes.
The qualified spellings work only in assertions. In `catch`, write
`ExceptionInfo`, `Exception` or `Throwable`.
Ordinary assertion events retain the source form and result. Simple equality
and comparison failures include evaluated operands. The reporter cannot
provide JVM stack frames.

### Excluded JVM facilities

* `*load-tests*` and `*stack-trace-depth*` control JVM compilation and stack
  rendering. Keep tests in separate namespaces and use `testing` labels.
* `file-position` requires a JVM stack. Include source context in the message.
* `assert-expr`, `assert-any`, `assert-predicate`, `try-expr`, `function?`
  and `get-possibly-unbound-var` belong to Clojure's extensible assertion
  compiler. Use predicates with `is` or publish an event with `do-report`.

For paired executable examples see the [shared project](../../tests/oracle/fixtures/public-tests).
From that directory run `suss pass.cljc`,
then repeat for `hooks.cljc` and `fail.cljc`. Run the same files with
`clojure -Srepro -M` and Clojure 1.12.6 with `src` on the classpath.
The last script intentionally fails.
