# Native project compilation through compiled phases

## Project roots and inspection

From the current working directory, Suss looks upward for the nearest
`deps.edn` or `deps.sus`. In the same directory `deps.edn` wins. The files
are independent. Use `suss --config path/to/deps.sus basis` to select the
legacy project explicitly. The global option precedes the command. Project
`compile` and `check` also accept their existing command-local `--config`.
Use a single selector.

For example, a `deps.edn` beside `src`, `resources` and `api.wit` can declare

```clojure
{:paths ["src" "resources"]
 :suss/worlds
 {:library {:namespace app.core
            :wit "api.wit"
            :wit-world "api"
            :exports {"api#calculate" app.core/calculate}
            :output "target/library.wasm"}}}
```

The native reader accepts one EDN map. It reads no code. Unrelated tooling
keys and inactive alias definitions are preserved. Unsupported active dependency coordinates
are diagnosed before source evaluation. The legacy `:deps` field in
`deps.sus` retains its separate package meaning.

Paths are relative to the manifest. Omitting `:paths` selects `src` and an
empty vector selects no roots. In the absence of a manifest, source commands
use `src` under the current directory and project builds require a manifest.
For analysis and explicit file or namespace builds, repeated `--src` options
replace the project roots and resolve from the invocation directory.
Physical duplicates are collapsed. Missing directories remain lookup
candidates for generated sources. Discovery of implicit `gen-world` entries
requires readable directories. Multiple distinct matches remain an error.

```sh
suss basis
suss basis --format json -n app.core
suss analyze -n app.core
suss check --world :library
suss compile --world :library
```

The basis reports absolute project and manifest paths and the ordered
source/resource roots. With `-n`, it also reports the resolved root and
relative source path. Local project code has a local root and no library or
revision. The `config-edn` field preserves the project EDN as canonical text
so tools can distinguish symbols, keywords and strings even in JSON.
Inspecting the basis does not compile or initialize source.

### Layers and aliases

Suss combines the default `src` path, optional `~/.clojure/deps.edn` (only
with `--clojure-user`), `~/.suss/deps.edn`, the project, and `-Sdeps` in
that order. `-Srepro` skips both user files. The argument to `-Sdeps` can
be an inline map or a file relative to the invocation directory. Relative
source paths in the combined configuration use the project directory, or the
invocation directory when there is no project. Legacy projects do not use
these layers.

```sh
suss -A:dev:test basis --format json
suss -Srepro -Sdeps '{:paths ["shared"]}' analyze -n app.core
suss -M:dev:test
suss -M:run
suss -M -m app.core argument
```

Use `-A` to select aliases for inspection, analysis or builds. Use `-M`
to prepend the winning `:main-opts` to a REPL, script, `-m` or `-e`
invocation. Remaining arguments after the main namespace belong to the
application. With `-M script.cljc`, everything after the script name becomes
`*command-line-args*` and the launcher suppresses the script return value.
Direct `suss script.cljc` still accepts budget flags and prints the result.
Missing aliases and selected JVM options produce warnings.
Inactive alias options have no effect.

An alias defined in multiple layers combines fields with later values
winning. Then selected aliases combine left to right. Extra paths come
before project paths, preserving first occurrence. Replacement paths and
dependencies (including legacy alias `:paths` and `:deps`) apply to the
project layer. Extra dependencies override direct coordinates. The basis
reports the effective configuration and the alias argument map separately
in `config-edn` and `argmap-edn`. The argument map retains function execution
options, defaults and overrides for inspection. Local coordinates use defaults and overrides during graph expansion.

### Invoking a function or tool

```clojure
{:aliases {:task {:extra-paths ["tools"]
                  :ns-default demo.task
                  :ns-aliases {t demo.task}
                  :exec-fn run
                  :exec-args {:count 1 :output {:pretty true}}}}}
```

```sh
suss -X:task :count 2 '[:output :format]' :edn
suss -T:task t/run '{:count 3}'
suss -P -T:task
```

The function takes one map. A leading symbol replaces `:exec-fn`. Simple
names use `:ns-default` and qualified names honor `:ns-aliases`. Arguments
are EDN data. Key/value pairs update defaults in order, vector keys traverse
nested maps and a final map overrides top-level keys. The launcher preserves
output from the function and discards its return value. Tool mode keeps
project aliases and starts from `["."]` without project dependencies.
User layers and `-Sdeps` still apply. Use `-Srepro` to omit user layers.
Tool mode changes the source basis and provides no security sandbox.
Prefix either mode with `-P` to resolve only.

For application arguments after `-m`, see the portable
[clojure.tools.cli subset](../../libraries/tools.cli/README.md).

### Running CLJC tests

Add a test source directory with a standard alias such as
`{:aliases {:test {:extra-paths ["test"]}}}`. A namespace such as
`demo.math-test` lives at `test/demo/math_test.cljc`.

```sh
suss -A:test test
suss -A:test test -n demo.math-test --seed 42 --junit report.xml
suss -A:test test --var demo.math-test/addition
suss -A:test test --include fast --exclude integration --watch
```

Automatic discovery selects `_test` files in application roots. Use
repeated `-n` to select other namespaces, including those in a dependency.
Repeated `--var` restricts the selection to named Vars. Each included
metadata key must be truthy and each excluded key false or absent.
The order is lexical by namespace and qualified Var unless a seed selects
a repeatable order within each namespace. The compiled `clojure.test/test-vars`
runs fixtures and assertions. The runner bypasses custom `test-ns-hook`
dispatch. Status 0 means all selected tests passed, 1 signals failures or
errors and 2 indicates an empty selection. A namespace that cannot load is
reported as `NAMESPACE/(namespace)`, and an assertion or exception in a
`:once` fixture as `NAMESPACE/(fixtures)`. The remaining namespaces still
run and appear in the reports. JUnit counts affected test
cases. The console counts individual failed assertions and errors.
Fixture and test output appears on the console and in JUnit `system-out`.

Use `--fuel` to set the per-input evaluation and compilation budgets.
For macro-heavy suites, override just the compilation budget with
`suss -A:test test --compile-fuel 1000000000`.

Watch mode runs each test namespace in its own compiled session. The
compiler records files and resolution probes for that run. An edit to an
observed input reruns the affected namespaces in fresh sessions. Discovery
also tracks added and removed test files. Reports combine the latest results
for the current selection. Restart after changing manifests or aliases.

### Local projects

A dependency can point to a sibling project or a subdirectory of a monorepo.

```clojure
{:paths ["src"]
 :deps {example/shared {:local/root "../common"}
        example/util {:local/root "../libraries"
                      :deps/root "util"
                      :deps/manifest :deps}}}
```

Each dependency needs a `deps.edn` at its selected root. Its production paths
and dependencies resolve from that directory. Its own development aliases
and build targets stay inactive. Project roots precede dependency roots.
Explicit `--src` replaces the project roots and keeps dependency lookup.
Only project roots contribute implicit `gen-world` targets.

Direct coordinates win over transitive ones. Different transitive local
roots for one library require an explicit choice. Use a direct coordinate
or a selected alias with `:override-deps`. A dependency excluded on one path
can still arrive on another. Inspect `libraries` and `trace` in `suss basis`
to see the selected roots, incoming edges and decisions.

```sh
suss basis -n example.shared
suss basis --resource templates/index.html
```

Resource inspection returns the first matching file under the ordered
roots and conveys no guest filesystem grant. Directory libraries using
`:deps/manifest :deps` are supported. Library preparation is explicit.

### Pinned Git source libraries

Use system Git and a full 40-digit commit ID. A tag may accompany an
abbreviated SHA (at least four digits). Suss checks the tag's commit against
the SHA. If a tag moves and a project adopts it, the shared cache follows the
new tag, so other projects pinned to the old one need a full SHA. The legacy keys `:sha` and `:tag` are accepted.

```clojure
{:paths ["src"]
 :deps {io.github.example/shared
        {:git/url "https://github.com/example/shared.git"
         :git/sha "0123456789abcdef0123456789abcdef01234567"
         :deps/root "libraries/shared"}}}
```

Replace the illustrative URL and commit with a real project. For standard
GitHub, GitLab, Codeberg, Bitbucket, Beanstalk and SourceHut library names
the URL can be inferred. Use SSH agents or HTTPS credential helpers for
private repositories. Absolute local Git repository paths are also accepted
in local configuration. A fetched manifest cannot request a host file
repository. Keep credentials out of manifests and URLs.

```sh
suss -P
suss -P -M:dev:test
suss --offline -M -m example.core
suss --offline compile -m example.core -o app.wasm
suss run app.wasm
```

Prefetch expands the basis without executing macros, build tasks or runtime
initializers. Git data lives under `~/.suss/git` or `SUSS_GIT_DIR`, separate
from the disposable compilation cache. One repository lock protects fetch
and atomic publication. Suss reads Git blobs directly and verifies the file
set and contents on reuse. Symlinks, submodules and unsupported file names
are rejected. Git LFS pointers remain pointer files. All transitive local
roots and source directories of a Git library must stay in its checkout.

Two transitive revisions of a library must belong to the same repository
and ancestry chain. The descendant wins and Suss recomputes the reachable
graph. Choose a direct pin or an override for divergent revisions. Suss keeps
a dependency while any selected path requests it without an exclusion, even
in override graphs where tools.deps drops it.

Use `-Spath` for ordered paths, `-Stree` for dependencies, `-Strace` for
selection decisions and `-Sdescribe` for the basis. `suss deps list` prints
selected projects and revisions. `suss deps why example/lib` shows a
requiring path and `suss deps find example.core` reports a namespace origin.
These commands resolve the active graph. Add `--offline` before the command
to disallow Git network access.

### Maven source libraries

`:mvn/version` selects a pinned release from Maven Central, Clojars or a
repository in `:mvn/repos`. Suss downloads the POM and JAR with system curl.
No JVM is used and class files are never read or executed.

```clojure
{:deps {com.stuartsierra/dependency {:mvn/version "1.0.0"}}
 :mvn/repos {"internal" {:url "https://maven.example.com/releases"}}}
```

Repositories need HTTPS or a `file://` URL. Suss asks Central and Clojars
first, then the others by name, so an added repository cannot replace a
public artifact. Redefine `"central"` or `"clojars"` to use a mirror. Each
artifact needs a SHA-256 or SHA-1 sidecar. For a private repository, set
`SUSS_MVN_NETRC` to a netrc file and keep credentials out of EDN.

A JAR must contain `.cljc`, `.cljs` or `.sus` sources. These files and other
resources are extracted under `SUSS_GIT_DIR`, or `~/.suss/git`, and verified on
reuse. The lock, `--offline` and `--locked` rules match Git libraries. Local
JARs work through `:local/root` and can have a sibling `lib.pom`. A local
directory with `:deps/manifest :pom` uses the source and resource directories
of its `pom.xml`, plus `src/main/clojure`. The lock records which of those
directories exist. Git omits empty ones, so remove them before locking.

Suss follows compile and runtime dependencies, parents, properties and managed
versions, scopes and exclusions. A child POM's declarations and properties
replace those of its parent. Top-level coordinates take precedence, then the
highest numeric release. Test, provided and optional dependencies are skipped.
These fail with an error:

- snapshots, `RELEASE`, `LATEST` and version ranges
- classifiers and dependency types other than `jar`
- dependency profiles, imported BOMs, wildcard exclusions and, in a local
  `pom.xml`, filtered resources
- conflicts between versions with qualifiers, such as `1.0-beta1`. Add an
  `:override-deps` entry.
- a dependency JAR without portable source, even if only JVM code needs it.
  Exclude it with `:exclusions`.

Requests for `org.clojure/clojure` and `org.clojure/clojurescript` appear in
`-Strace` as `platform-provided`. They never replace the bootstrap, enable a
host branch or install a JVM.

Resolving a library does not make it portable. Many libraries supply only
`:clj` and `:cljs` branches, so their functions have no Suss implementation.
Check one with `suss compatibility -n NAMESPACE`.
`com.stuartsierra/dependency` 1.0.0 from Clojars runs unmodified. No unmodified
Maven Central library has been verified yet; see
[#917](https://github.com/bobby/suss/issues/917).

### Publishing a source library

A Suss library is an ordinary source JAR. Put portable code in `src` with
`:suss` or `:default` branches wherever `:clj` and `:cljs` differ. Build the JAR
and POM with your existing Clojure tools, keeping sources at the JAR root and
including the license. Then test the published form before releasing it.

1. Install or deploy to a `file://` repository.
2. In a separate project, set `:mvn/repos` to that URL and require the library.
3. Run `suss -P`, then `suss --offline test -n YOUR-TEST-NAMESPACE`.
4. Publish the same JAR and POM to Clojars, following its
   [deployment guide](https://github.com/clojars/clojars-web/wiki/Pushing).

Clojars requires a verified group and a deploy token. Suss does not upload
artifacts and never needs that token.

### Reproducing a dependency graph

Run these commands with the same configuration and aliases each time.

```sh
suss -Srepro -P
suss -Srepro deps lock
suss -Srepro --offline deps verify
suss -Srepro --offline --locked --no-cache compile -m example.core -o app.wasm
```

Commit the optional `suss.lock.edn` beside the project manifest. Version 1
records selected aliases, a hash of effective configuration and arguments,
dependency edges, manifest hashes, Git commits and content hashes. Local
dependencies include all files in their declared roots except Git metadata.
Keep build outputs outside these roots. Locking rejects a local root that
contains the consuming project lockfile. Narrow the library’s `:paths` to
exclude it. `-Strace` includes the requested commit for resolved Git edges,
including superseded pins, with its URL and tag. `deps list`,
`deps why` and `-Stree` also print the URL, tag and `:deps/root` of each
selected Git library. Missing roots, nested symlinks and
special files prevent locking. Application sources can change independently.

`deps lock` creates the file or verifies an existing one. After reviewing
a change, use `deps update` to replace it atomically. This snapshots the
pins already in the manifests. It never edits a dependency coordinate.
`--locked` requires a matching snapshot before compiling or evaluating.
Use `--offline` separately to prevent fetching missing Git inputs. A
standalone `suss run` uses the component without resolving project sources.

`deps check` checks dependency roots and verifies a lock if present.
`deps outdated` compares Git revisions with each repository’s current
default branch tip. A difference can also mean a divergent branch or
a deliberately pinned release. This query requires remote access.

## Inspecting local WIT and providers

A contract declares the types an application uses. The application can
select a provider built by any language toolchain that produces a WebAssembly
component. Suss reads the component and checks its types without executing
initializers, invoking the foreign toolchain or granting capabilities.

For example, put this in `wit/codec.wit`.

```wit
package demo:codec@1.0.0;
interface api { encode: func(x: u32) -> u32; }
world app { import api; }
world provider { export api; }
```

The application can declare its contract and provider in `deps.edn`.

```clojure
{:suss/wit {demo/codec {:local/root "wit"}}
 :suss/components {demo/native {:local/root "vendor/codec.wasm"
                                :wit demo/codec :wit-world "provider"}}
 :suss/builds {:app {:wit demo/codec :wit-world "app"
                     :providers {"demo:codec/api@1.0.0"
                                 {:component demo/native}}}}}
```

- `suss basis --contracts-only --format json` checks the contracts and
  selected world imports with no provider files present. Each WIT root can
  be a file or a directory with dependencies in `deps/`. A source library
  may supply `:suss/wit` relative to its own manifest.
- `suss basis` also reads the component files and reports their hashes,
  imports and exports. `suss deps check` validates the same wiring.
  A component can declare a target world to check its entire interface.
  A binding defaults to the import name and can use `:export` to select
  a differently named export. A matching name still requires compatible
  component types. Bare core modules are rejected.
- Selected aliases can replace package and component entries. Build aliases
  override fields of the named build before world inheritance.
  A build can also refer directly to a WIT path. Existing `:suss/worlds`
  paths and explicit Runtime Var mappings retain their compilation behavior.

These commands inspect wiring. They do not compose or run the declared
providers. Remote WIT and component coordinates participate in the
dependency lock. Local WIT and provider files remain editable build inputs.

### Retrieving prebuilt artifacts

Use `:git/url`, a pinned `:git/sha` and a relative `:deps/root` naming a WIT
directory or component file. These coordinates in `:suss/wit` and
`:suss/components` use the verified Git tree without interpreting a foreign
build manifest. No preparation hook runs.

An OCI coordinate names the registry and repository separately from
the version tag or immutable manifest digest.

```clojure
{:suss/wit {demo/api {:oci/repo "registry.example/demo/api" :oci/version "1.0.0"}}
 :suss/components {demo/service {:oci/repo "registry.example/demo/service"
                                 :oci/version "2.0.1" :wit demo/api :wit-world "api"}}}
```

Install ORAS on PATH for online registry access. Configure private
credentials with ORAS separately. Credentials and URL schemes are
invalid in the repository field. Use HTTPS. For an isolated local test
registry on 127.0.0.1 with an explicit port, set
`SUSS_OCI_LOOPBACK_HTTP=1` to opt into HTTP.

```sh
oras push registry.example/demo/api:1.0.0 api.wit:application/wit
oras push registry.example/demo/service:2.0.1 provider.wasm:application/wasm
suss -Srepro deps lock
suss -Srepro --locked -P
suss -Srepro --offline --locked deps check
```

Each artifact uses a single raw layer. Publish self-contained text WIT
or an encoded package with its dependencies. Use a Git tree for unpacked
packages with a deps directory. Multi-layer archives and external layer
URLs are unsupported. The WIT package version is independent of the
registry tag. Use `:oci/digest "sha256:…"` to pin a manifest directly.
For a tag, commit the generated lock before offline use. The lock records
the manifest and payload digests. `deps update` refreshes tag selections.
An offline cache miss or changed payload fails. No registry client is
required for locked offline builds with a populated cache.

### Composing a deployable component

Given the `:app` declaration above and a compiled consumer `app.wasm`,
inspect the graph and then embed the providers.

```sh
suss compose app.wasm --build app --plan
suss compose app.wasm --build app -o bundled.wasm
```

Both commands check the consumer against its WIT world, type-check the
connections, validate the composed bytes and print the plan as JSON.
`--plan` does not publish a component. The plan lists instances, hashes,
edges, public exports and remaining host imports. Only application exports
are public. The input and provider components are embedded in the output.
Each invocation reads the provider bytes again.

For development, `suss run --build app app.wasm --invoke run` links the
uncomposed consumer in memory and executes it on the same native host.
Supply grants before the component path. Each invocation checks the
current providers and starts a fresh store. Handles and provider state
last only for that invocation. A missing or incompatible provider fails
before execution. Browser builds and HTTP serving require packaging first.
Omit `--build` when running a bundled output without project files.

For a build that emits an external requirements report, pass
`--requirements FILE.json` to `compose`. The file contains exactly the
consumer's imports and exports before wiring, for example
`{"imports":["next"],"exports":["run"]}`. The planner verifies both sets
against the actual component and checks its type against the selected WIT
world. It includes those names in the plan under `requirements`. An
omitted import can only pass when WIT permits narrowing and neither
explicit wiring nor `:required-imports` demands it. Host capabilities after
wiring appear separately in `host-imports`. The native compiler does not
currently write an external report.

A provider declaration can itself have `:providers`. By default each
component has one shared instance per application instance. Use
`:instance "other"` on a binding for a separate instance. Cycles and
conflicting instance names are errors. Use `:required-imports ["name"]`
on the build to assert an import must survive compilation.

Every remaining import needs explicit `:host-imports ["name"]` on the
consuming build or provider. This only leaves the import for a host to
supply. It grants no access to files, environment variables or the network.
The usual runtime grants still apply. For a browser build, JavaScript passes
these imports to [`initialize`](browser.md#compile-a-library). Composition uses the Rust
`wasm-compose` library with the same parser version as the compiler.
The [Component Model composition guide](https://component-model.bytecodealliance.org/composing-and-distributing/composing.html)
describes the corresponding WAC workflow.

### Migrating a legacy project

In the project directory, run `suss config migrate --dry-run` to inspect
the proposed EDN, then `suss config migrate` to create `deps.edn` alongside
`deps.sus`. This maps `:src-paths` to `:paths` and qualifies `:worlds`,
`:build-dir` and `:optimize` under `suss`. Nonempty legacy `:deps` need
manual review because their WASI versions are not Clojure coordinates.

The legacy file stays untouched. If `deps.edn` already exists, dry run
includes its unrelated data and reports conflicting keys. Migration never
replaces an existing manifest. With both files present, discovery selects
`deps.edn`. Use `suss compile --config deps.sus` to compare the old build.

### Checking a portable namespace

```sh
suss -Srepro --offline deps check
suss -Srepro --offline compatibility -n example.core
suss -Srepro --offline -A:test compatibility -n example.core-test --test --fuel 1000000000
```

The compatibility command prints JSON. Save the report alongside the
selected revision and the upstream license. Use a separate report for a
patched library. The reader selects the first matching `:suss` or
`:default` branch before source discovery. No JVM or JavaScript branch
is enabled by a file extension.

Source observations include dependency files. The definition list covers
the requested namespace's analyzed Runtime declarations, including unused
definitions. Emitted counts stay null without linker evidence. Analysis
can execute compiled macros. Only `--test` runs the suite, including
Runtime initializers. A completed suite reports compilation and execution
separately from assertion outcomes. A session failure before results leaves
both stages unknown. An empty selection, a failed stage or failing tests
produce a nonzero exit.

When analysis fails, `problem` identifies the failing source. It gives the
library, revision, path, line, column, form and a suggested alternative. Its
`kind` is one of these.

| Kind | Cause |
| --- | --- |
| `java-interop`, `java-import` | An active form uses a Java class |
| `javascript-api`, `npm-module` | An active form uses a JavaScript global or module |
| `jvm-only-macro`, `jvm-only-namespace` | The namespace exists only as a `.clj` file, given in `jvmSource` |
| `missing-namespace` | No source root contains the namespace |
| `unresolved-name` | A name has no definition for `:suss` or `:default` |
| `unsupported-form` | Any other analysis error |

The kind is inferred from the name and only selects the suggestion. An
undefined portable type with a capitalized name is also reported as
`java-interop`. A method call such as `(.getTime x)`
has no static receiver, so analysis accepts it and running the tests finds
the missing method.

### Named project builds

Use `suss check --build app` to compile and validate without publishing,
then `suss compile --build app` to write the selected output. The build
can inherit an existing world and override target-specific settings.

```clojure
{:suss/worlds {:api {:namespace app :wit "app.wit" :wit-world "api"
                     :exports {"run" app/run} :output "app.wasm"}}
 :suss/builds {:app {:world :api :target :wasi}
               :web {:world :api :target :browser :output "dist"}}
 :aliases {:dev {:suss/build :web :suss/build-dir "target/dev"}}}
```

A build may also declare the world fields inline. Build settings override
inherited fields. The CLI build name takes precedence over an alias or
project `:suss/build`. With neither, `suss compile` and `suss check` process
every named build, or the `:suss/worlds` entries of a project without builds.
Each compiled output needs an `:output`, which a build can supply for its
world. Other commands do not need one. If a build exists only for
`suss compose` or `suss run`, set `:suss/build` or pass `--build`.
Builds with different `:build-dir` values must be selected one at a time.
Use either `--build` or `--world` for an explicit selection. `--world` names a
`:suss/worlds` entry. The WASI target uses the selected component
world. Declaring a target grants no capabilities.

When a build has provider wiring, the compiler first builds the consumer
then runs the same composition checks used by `suss compose`. Swapping a
provider reruns composition even on a compilation cache hit. See
[selecting definitions](#selecting-definitions-in-a-named-component-build) for
`:tree-shake`, `:keep-vars` and `:keep-namespaces`.

## Project compilation

Native `suss compile --config deps.sus` uses the portable source/AOT pipeline.
Project compilation creates an isolated compiled Macro session for each selected
world and defers Runtime initialization to component instantiation. It does not
call the prototype compiler or its tree-walking macro evaluator.

Use `suss check` to compile and validate each component without writing
the configured outputs. For example, `suss check --config deps.sus --world :library`
selects only the library below. The command accepts project compilation
options, including `--compile-fuel`. Compile-time macros run. Runtime
initializers do not. Validation checks component types and explicit WIT
mappings. It does not establish that a host supplies the imports or that
the output directory is writable. [`suss doctor`](../../examples/wasi/README.md#check-host-support)
checks the native host against the pinned WASI worlds.

A world may configure its entry namespace, selected WIT world and exact exported
paths explicitly:

```clojure
{:src-paths ["src"]
 :worlds
 {:library {:namespace app.core
            :wit "api.wit"
            :wit-world "chosen"
            :exports {"api#calculate" app.core/calculate}
            :output "library.wasm"}}}
```

Paths are relative to the configuration file. `--world :library` selects one
project entry; otherwise all entries compile in sorted name order before outputs
are replaced. `:namespace` accepts an unqualified namespace symbol or string;
`:exports` maps nonempty WIT-path strings to qualified source symbols. Interface
functions require explicit mappings. Unambiguous freestanding exports may use
source metadata shorthand, with explicit mappings taking precedence. All existing
selected-WIT unsupported-feature diagnostics remain in force.

Without `:namespace`, existing `(ns app.core (gen-world :library) ...)` groups are
discovered through the same namespace grammar as dependency and source preparation.
The target directive is a retained Suss project extension, not a ClojureScript
core form. It has no Runtime or Macro effect. Discovery accepts .sus/.cljs/.cljc,
selects portable conditionals, sorts canonical source paths, deduplicates repeated
physical roots and avoids directory symlink cycles. Dependencies initialize before
the requiring source. A selected root already prepared as a dependency is not
replayed; other selected roots retain their deterministic order and effects.

Selected input text/forms are immutable. When a selected source is also read by
dependency preparation, differing text rejects compilation. Namespace mismatches,
ambiguous sources, malformed/duplicate target declarations and conflicting configured
targets fail before that input's macro preparation. Nonempty project `:deps` is
explicitly unsupported until published dependency loading is implemented; the
configuration cannot silently drop it. Project-mode CLI WIT/source/output overrides
are rejected rather than ignored; configure those settings per world.

Evidence:

- The parent-code command regression fails because the configured namespace is
  ignored and the prototype searches only for gen-world sources. The fixed five
  command/artifact tests execute successfully (5 passed, 0 failed).
- An explicitly selected WIT world/interface and freestanding shorthand execute
  compiled macros with separate phase counters, typed42/6 and effects1->3 after GC
  in two fresh Stores. A later invalid selected world preserves both prior outputs.
- Three grouped roots across all accepted extensions and repeated physical roots
  execute shared initialization once and an independent root effect: counter11,
  typed42/12, GC and two Stores. Unix also executes the directory cycle fixture.
- Configuration/namespace/selection errors preserve output. A Runtime throw compiles;
  each fresh component Store independently decodes the original17 before later99.
- An actual skipped-core regression failed because bootstrap provisioning suppressed
  explicitly selected source. Only sources prepared during the batch now suppress
  later roots; both project and namespace core entries execute42/24 after GC in
  two Stores. All original assertions remain.
- Both phase images/manifests reproduced exactly without Java; bootstrap4, existing
  affected CLI37, configuration4, compiler module/phase14 and Python118 pass. The
  final phase image regeneration and reproduction also pass at the updated compiler
  identity, with four executing bootstrap tests.

No shared runtime layout or upstream source form was ported. Independent review,
unfiltered baseline and final-head CI remain required. Native main/official command,
component-host migration and evaluator retirement are still open. This does not
complete rich portable environments, published dependencies, pending-I/O cancellation,
live-value accounting or M3. The scalar AOT boundary is still a development subset.

Independent review reproduced selected worlds silently overwriting a shared output,
then added preflight rejection for lexical and symlink output aliases, including
absent targets. The executing regression preserves prior artifacts and validates
the allowed single-world selection with typed calls after GC in two fresh Stores.
It also reproduced project routing silently ignoring `--main` without source and
a positional configuration alongside `--config`; explicit errors now preserve
outputs. All original project assertions remain in place. These are CLI-only fixes.

### Selecting definitions in a named component build

A `deps.edn` project can select a separate set of Runtime definitions for each
output. For example, both builds below use the same world and entry namespace.

```clojure
{:paths ["src"]
 :suss/worlds {:api {:namespace app :wit "api.wit" :exports {"run" app/run}}}
 :suss/builds {:small {:world :api :output "small.wasm" :tree-shake true
                       :keep-vars [callbacks/notify] :keep-namespaces #{plugins}}
               :full {:world :api :output "full.wasm" :tree-shake false}}}
```

Run `suss compile --build :small` or `suss compile --build :full`. With
`:suss/builds` present and no `:suss/build`, the default outputs are the named builds. A build may
supply the world fields directly. A referenced `:world` supplies defaults for
omitted fields. When two builds inherit `:api`, both select sources with
`(gen-world :api)` and validate explicit namespaces against `:api`. Each
entry in a project link report has a `build` field naming the output
selection, such as `:small` or `:full`. A selected alias may supply `:suss/builds` entries. Its fields
replace the corresponding fields of the same named project build before CLI
overrides are applied. The per-build root collections accept sets or vectors of
symbols. Explicit CLI keep flags add to these roots and enable linking.
A retained namespace that defines only macros is an error.
`--tree-shake` enables linking with the configured roots, and
`--no-tree-shake` disables it and clears inherited roots. Combining a disabled
policy with keep roots at the same level is an error. An explicit selection
takes precedence over `SUSS_AOT_CORE`. Choices apply independently to each
world and leave the resolved dependency basis and WIT exports unchanged.

Use `--why-kept callbacks/notify` to inspect the retaining publication paths.
See [source preparation](compiled-aot-source-preparation.md) for report fields
and the limits of the current analysis.

### Previewing a foreign configuration

```sh
suss config import shadow-cljs.edn --dry-run --world api
suss config import build.edn
suss config import deps.cljs
suss config import bb.edn
suss config import project.clj
```

Import always previews EDN on stdout. Source locations and untranslated
settings go to stderr. No file is written. Compare the preview against
the adjacent `deps.edn` and save it separately before adopting it.
A conflicting setting stops the preview. The original files retain all
foreign settings. Unknown keys already in `deps.edn` stay in the preview.

Paths, literal dependency coordinates and qualified task calls with a
literal argument map can be reused. Leiningen input must be a literal
`defproject`. Dynamic forms and hooks never run. Maven coordinates use the source JAR resolver. A Babashka task becomes an `-X` alias
whose implementation must compile independently on Suss.

For a browser entry, define the WIT world and explicit exports in the
adjacent `:suss/worlds` first. Pass its name with `--world` to import a
single namespace entry and output directory. A shadow-cljs build needs one
module with an `:init-fn` or a single entry in `:entries`. Suss does not
call the `:init-fn`, so export it and call it from the page. Review the
output path before compilation. JavaScript files, npm packages, Closure options and
foreign scripts have no implied WebAssembly equivalents. See the
[ClojureScript compiler options](https://clojurescript.org/reference/compiler-options)
and [foreign dependency format](https://clojurescript.org/reference/packaging-foreign-deps).

The basis reports `data_readers.cljc` registrations from active roots.
Use qualified handler symbols in a single map. Conditional branches
follow ordinary Suss selection. Duplicate and reserved tags fail, and
`deps check` resolves the portable handler namespace. Registration
inspection never invokes handlers or enables custom tags in manifests.

### Build tasks

See [suss.build](../../libraries/build/README.md) for isolated tool aliases,
explicit build grants, portable preparation and release packaging.

## Starting a project

Run `suss new portable org.example/my-lib` in the parent directory. The
command creates `my-lib/`, refuses existing destinations, and maps
`org.example.my-lib` to `src/org/example/my_lib.cljc`. Use lowercase names
and hyphens. The other templates use the same layout.

| Template | First command inside the project |
| --- | --- |
| app | `suss -M:run` prints 42 |
| lib | `suss -Srepro -A:test test` runs the shared assertion |
| portable | Run the three CI jobs below |
| component | `suss check --build app`, `suss compile --build app`, then `suss run target/app.wasm --invoke answer` |
| browser | `suss compile --build app`, then serve the project over HTTP and open index.html |

For a portable library, run this CI step on a worker with Suss, Clojure CLI,
a JDK and Node installed. Run each command from the same checkout. Each
target should report one test and one assertion. Only the JVM and CLJS
jobs require Java. Keep JVM-specific dependencies in inactive aliases.

```yaml
- name: Check shared source
  shell: bash
  run: |
    set -eu
    clojure -Srepro -M:jvm
    clojure -Srepro -M:cljs
    suss -Srepro -A:test test
```

To adopt Suss in an existing project, generate a sibling and compare
`deps.edn` and the CLJC test namespace before copying settings. Check
`suss -Srepro -A:test -Spath` for shadowed sources and run
`suss compatibility -n org.example.my-lib` for phase-specific diagnostics.
Put platform code behind reader conditionals with a `:suss` or portable
`:default` implementation. Re-run all three targets after each change.

Choose a license and retain dependency notices before distribution. Tag the
library source with its manifest, license and resources. Pin the full commit
in consumers. For a component distribute the WIT file, compiled component
and the coordinates illustrated by provider.edn, adjusting local paths to
the consumer directory. For a browser deployment serve index.html and the
complete dist directory together with the Wasm MIME type.
