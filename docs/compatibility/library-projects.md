# Unchanged Clojure library projects

The [library lock](../../tests/oracle/libraries.json) identifies independent
projects by repository, Git commit, license, SHA-256 hashes, classpath roots
and namespaces. The [upstream files](../../vendor/portability/) are exact
copies, including the original licenses. They are test inputs only.
The [shared observer](../../tests/oracle/fixtures/library-run.cljc) listens
to public `clojure.test` events on both hosts. It delegates to the original
reporter and prints a count for every named test Var and the entire namespace.

| Project | Workload | License |
| --- | --- | --- |
| [lambdaisland/ansi](https://github.com/lambdaisland/ansi/tree/76a239f820e8f85790cf5b578ad0f08c8e24cf75) | Escape parsing, state changes and text rendering | MPL-2.0 |
| [clojure/math.combinatorics](https://github.com/clojure/math.combinatorics/tree/4141ccab0bb1657c6c994472b081138db490114f) | Lazy enumeration and exact counts | EPL-1.0 |
| [weavejester/medley](https://github.com/weavejester/medley/tree/5dd8b6848be90c73312b09baeee693a53536e719) | Collection operations and transducers | EPL-1.0 |

Each test namespace depends on its own library and Clojure's bundled
namespaces. The development JVM uses Clojure 1.12.6 with spec.alpha 0.5.238
and core.specs.alpha 0.4.74. It selects `:clj` and `:default`. Suss selects
`:suss` and `:default`. The tests receive no filesystem, network or other
WASI grants. Each invocation uses a fresh project root. Only the pinned
source and test files are made available for namespace resolution.

## Reproduce

Run from the repository root. The first two commands run in the ordinary
CI baseline. The third replays the upstream suites with the Clojure CLI
and requires a development JVM.

```sh
python3 scripts/oracle.py --check
cargo test --locked -p suss-cli --test cli_macro -- unchanged_library_projects library_controls --test-threads=2
python3 scripts/oracle.py --libraries
```

The CLI test first requires the library alone, then runs the original test
namespace in a fresh process. The lock records either the specific load
error or a tuple of pass, fail and error counts per test. An unexpected
improvement also fails the baseline so the observation can be reviewed.
A matching blocked or failing result means the comparison is reproducible.
A library passes unchanged only when all JVM test identities execute,
all assertions pass and there are no skips. Keep missing tests and blocked
projects in the denominator. The controls reject an empty test namespace,
a deliberate failure, an unavailable dependency, altered pins and a
substituted test with the same assertion count.

## Add a project

1. Choose a revision with shared source and tests. Check the license,
   reader branches and dependencies. Publish the selection and hashes
   before observing Suss results.
2. Preserve each original file under `vendor/portability/<repository>/`
   at its upstream relative path. Include the license. The current schema
   supports one shared source namespace and one test namespace per project.
   Extend the classpath and checks explicitly before adding dependencies.
3. Add the repository, revision, license, two namespaces, source and test
   roots, and file hashes to the lock. Record the named JVM assertion
   counts using the shared observer and verify with `--libraries`.
4. Inspect the CLI run for that row. Review each missing or failing case
   against the JVM and record the exact observations or blocking diagnostic.
   Run both CI commands and publish the complete comparison on the issue.
   Keep any experiments with patched sources separate from this corpus.
