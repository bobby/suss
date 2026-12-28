# Application options for Suss

Use a local dependency on this directory or a pinned Git dependency on Suss
with `:deps/root "libraries/tools.cli"`. In a shared project select this
library in a Suss alias and the upstream artifact in the JVM alias.

```clojure
(ns demo (:require [clojure.tools.cli :as cli]))

(def specs
  [["-h" "--help" "Show help"]
   ["-v" "--verbose" "Increase verbosity" :default 0 :update-fn inc]
   [nil "--tag TAG" "Add a tag" :default [] :multi true :update-fn conj]])

(defn -main [& argv]
  (let [{:keys [options arguments errors summary]} (cli/parse-opts argv specs)]
    (println (if (:help options) summary (or errors [options arguments])))))
```

The two-argument parser supports vector specs with a required long name,
optional short name, one description and key/value settings. It supports
short clusters, attached values, `--key=value`, `--`, positional arguments,
`:id`, `:default`, `:default-desc`, `:parse-fn`, one predicate/message pair
in `:validate`, `:assoc-fn`, and `:update-fn` with or without `:multi`.
Use nonthrowing callbacks. Exceptions propagate. Map specs, negated flags,
parser settings and the deprecated `cli` function are outside this subset.

This original Suss implementation is distributed under the repository
licenses. Its behavior was compared with [tools.cli at d9f36ca](https://github.com/clojure/tools.cli/tree/d9f36ca7b542bd9b49e5ee80bccf57a6242c83b5)
(EPL-1.0). No upstream code is redistributed.
