# clojure.spec

Require `clojure.spec.alpha` as in JVM Clojure:

```clojure
(require '[clojure.spec.alpha :as s])

(s/def ::port (s/int-in 1 65536))
(s/def ::host string?)
(s/def ::server (s/keys :req-un [::host ::port]))

(s/valid? ::server {:host "a" :port 80})                         ;; => true
(s/conform (s/cat :op keyword? :args (s/* int?)) [:add 1 2])     ;; => {:op :add, :args [1 2]}
(s/explain-str ::port 0)
;; => "0 - failed: (int-in-range? 1 65536 %) spec: :user/port\n"
```

All macros and functions of `clojure.spec.alpha` are there: the regex
operators, `keys`, `merge`, `and`, `or`, `tuple`, `every`, `coll-of`, `map-of`,
`multi-spec`, `fspec`, `fdef`, `conform`, `unform`, `explain-data`, `form`,
`assert` and the rest. The [spec corpus](../../tests/oracle/spec-cases.json)
compares them with Clojure 1.12.6, including the data that `explain-data` and
`form` return. `clojure.core.specs.alpha` has the specs of `let`, `defn`, `ns`
and other core macros.

A macro can check its arguments with a spec, also with one that its library
defines after the macro. It does not see a spec that a function registers when
it is called, as in `(defn register! [] (s/def ::port int?))`.

Reloading `clojure.spec.alpha` itself does nothing, so the specs of the other
namespaces keep working after `:reload-all`.

## Differences

- **No generators.** They need `test.check`, which Suss does not have. `s/gen`,
  `s/exercise`, `s/exercise-fn` and the functions of `clojure.spec.gen.alpha`
  throw and say so. `:gen` and `s/with-gen` are accepted. To conform a function
  to an `fspec` also generates its arguments, so it throws too.
- **No `clojure.spec.test.alpha`.** Suss can't `instrument` or `check`
  functions. Requiring the namespace gives an error that says so.
- **`s/fdef` of a macro does not check its calls.** JVM Clojure does when it
  expands the macro. Call `s/conform` or `s/valid?` in the macro instead.
- **`s/*compile-asserts*` does not remove `s/assert`.** Use `s/check-asserts`
  to turn assertions on and off.

## Source and license

Both libraries are ports of Clojure's own: `org.clojure/spec.alpha` 0.5.238 and
`org.clojure/core.specs.alpha` 0.4.74, the versions that Clojure 1.12.6 uses.
Their source has the copyright notice and the
[Eclipse Public License 1.0](../../runtime/core-import/epl-v10.html). The
[source files](../../crates/suss-compile/src/portable/stdlib/) give the SHA-256
of the original and what was changed. A program that does not require them does
not contain them.
