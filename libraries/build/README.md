# Compiled build tasks

Add this library to an isolated tool alias. The example assumes the Suss
checkout sits alongside the application and an existing named build
`:app` writes `target/app.wasm`. Keep project tests under `test`.

```clojure
{:aliases
 {:build {:extra-deps {suss/build {:local/root "../suss/libraries/build"}}
          :ns-default build :suss/build-task true}
  :test {:extra-paths ["test"]}}}
```

Define the orchestration in `build.sus` or `build.cljc`.

```clojure
(ns build (:require [suss.build :as b]))

(defn clean [_] (b/delete {:path "target/app.wasm"}))
(defn compile-app [_] (b/compile-app {:build :app}))
(defn release [opts]
  (b/plan (b/create-basis {})
          (b/test {:alias :test})
          (compile-app opts)
          (b/package {:from "target/app.wasm"
                      :to "target/release.wasm"})))
```

```sh
suss -Srepro -P -T:build
suss -Srepro -P -A:test
suss -Srepro -P
suss -Srepro --offline --allow-build -T:build clean
suss -Srepro --offline --allow-build -T:build compile-app
suss -Srepro --offline --allow-build -T:build release
```

In CI, commit a lock for the project (`suss -Srepro deps lock`) and verify
it before running the task. Fetch every selection the steps use, then run
the release without network access.

```sh
suss -Srepro --locked -P
suss -Srepro -P -A:test
suss -Srepro -P -T:build
suss -Srepro --offline --allow-build -T:build release
```

A lock describes one alias selection, while the steps select the project,
its tests and the tool separately. A build task therefore rejects `--locked`. `deps prep` checks the lock of
the current selection only, not that of the prep tool.
Pin Git dependencies to full commits, use a clean checkout, and rely on the
task's exit status. Any failing step makes the command fail.

The plan is an ordered vector of operations. A marked alias requires
`--allow-build` before `-T` or `-X`. Prefetch and dependency inspection
never run the task. The grant authorizes invoking this Suss executable
for basis inspection, test and named compilation under `-Srepro --offline
--no-cache`. It also authorizes deletion and publication under `target/`.
Use a dedicated checkout with trusted tooling and no concurrent writers.
No shell, arbitrary process or network operation is exposed. Run any
JVM-only build.clj or other host steps separately.

The first failing step ends the plan with a nonzero exit. A package step
validates a component before replacing its destination. Completed steps,
including deletes, are not rolled back. Keep the release destination
separate from intermediate files.

To prepare a local library explicitly, declare
`:deps/prep-lib {:alias :build :fn compile-app :ensure "target/app.wasm"}`.
Run `suss -Srepro --offline --allow-build deps prep` in that library.
Suss verifies the declared project-relative file or directory after the
tool exits. Consumers check the marker during acquisition. Git checkouts
are immutable, so publish required outputs with the dependency or use
a separately prepared local root.
