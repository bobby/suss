# Core compatibility report

Start with the [migration guide](core-migration.md) for runnable examples.
Look up a name on this page to see which host dependencies it has, how
its behavior changes and which alternatives work in a portable component.

The [standard library guide](https://github.com/bobby/suss/blob/main/docs/runtime/standard-libraries.md)
covers math operations, tree traversal, text I/O and pretty printing. The [testing guide](https://github.com/bobby/suss/blob/main/docs/runtime/testing.md)
covers the public `clojure.test` namespace.

## Differences from JVM Clojure

| Area | What to expect in Suss |
| --- | --- |
| Characters | A character is a UTF-16 string of length one. `(char? "a")`, `(string? \a)` and `(= \a "a")` are true. Character literals and equivalent string keys collide. `pr-str` prints the quoted string. Sequence, parsing and replacement functions accept these values wherever they accept strings. |
| Text | Indexing and slicing use UTF-16 code units. An astral character takes two positions. A lone surrogate can exist inside Suss. Passing it as a WIT string fails Unicode validation. |
| Numbers | Longs, doubles, BigInts, ratios and BigDecimals are distinct. `float` rounds to binary32 and returns a double. `double?` therefore accepts the result. JVM boxed classes and primitive overload selection have no portable equivalent. |
| Namespaces | Use literal imports in the leading `ns` form. Interactive top-level `require` and `in-ns` affect following forms. There is no ambient classpath or runtime loading of a computed library. Macro and Runtime environments are separate. Reader conditionals select `:suss` and `:default` in source order. Neither `:clj` nor `:cljs` is selected automatically. |
| Host interop | Java class names, constructors, reflection, monitors and static calls are unavailable. Use Suss types and protocols or declare a WIT import. Catch `Exception`, `Throwable`, `ExceptionInfo` or `:default` and inspect `ex-data`. More specific JVM exception classes are compile errors. |
| Reading | `clojure.edn/read` and `clojure.edn/read-string` read data. Reader evaluation cannot run arbitrary code. `#inst` stores epoch milliseconds and prints in UTC. The portable value exposes milliseconds without a JVM Date object. |
| Pattern matching | Use the portable regex engine and its match cursor. Java Pattern and Matcher methods and Java-specific extensions are outside the portable contract. |
| Printing and formatting | `format` uses fixed decimal punctuation and supports a subset of the JVM formatter. Locale, date and scientific directives are unavailable. Output and elapsed time depend on host capabilities. |
| Subvectors | A negative index in `assoc` always throws. Clojure can write outside the view when the translated index still falls inside the backing vector. See the [subvector decision](https://github.com/bobby/suss/blob/main/docs/design/suss-0.3.1.md#12-session-protocol-and-decisions). |
| Packed arrays | `aget` returns a long or double for numeric elements. `aset` applies the element cast. JVM reflection can reject the corresponding arguments. The array type is a callable Suss value. See [typed storage and casts](https://github.com/bobby/suss/blob/main/docs/runtime/packed-arrays.md#differences-from-clojure). |
| Namespace inspection | `ns-refers` maps names to qualified symbols. Use `ns-resolve` for a Var in a compiled session. See [namespace operations](https://github.com/bobby/suss/blob/main/docs/runtime/runtime-namespaces.md#differences-from-clojure). |
| Object identity and printing | Printed identity hashes are assigned locally. Strings, numbers and booleans have their Clojure type names, such as `java.lang.Long`. Other core type names use `suss.core`. Functions print as objects. The default printer handles types without a dedicated method, including under `*print-dup*`. Custom printer methods match exact types. See [printing](https://github.com/bobby/suss/blob/main/docs/runtime/printing.md). |
| Errors | An `ex-info` value has an empty printed trace and no JVM stack locations. Its string form starts with `suss.core.ExceptionInfo`. Errors print as `#error` maps, as in Clojure. See [error rendering](https://github.com/bobby/suss/blob/main/docs/runtime/printing.md). |
| Mutable values | Typed arrays use component storage. The two-argument `object-array` fills every slot with the supplied value, even for a collection. `conj!` also accepts a variadic tail. |
| Work and state | Core futures and agents make progress cooperatively at waits. Timeouts cannot enforce wall-clock deadlines. Ref transactions stage writes and sends on one thread. Complete pending work before entering `dosync`. For suspending host calls use `suss.async`. |
| Built-in types | The compiler seals internal fields and most storage constructors. Generated factories can reject user construction. Use collection and reference functions. The internal Delay and MultiFn layouts include extra state. An IFn call supplies the receiver implicitly. |

The [language design](https://github.com/bobby/suss/blob/main/docs/design/suss-0.3.1.md#4-observable-language-semantics)
and [numeric decisions](https://github.com/bobby/suss/blob/main/docs/adr/0003-clojure-numeric-tower.md)
give the contracts behind these choices. The suite section below distinguishes
known gaps from deliberate platform differences.

## Reading the JVM coverage numbers

The [Clojure 1.12.6 snapshot](https://github.com/bobby/suss/blob/main/docs/compatibility/jvm-core.json)
has 679 distinct public names. Count a name once across both phases,
including declarations, protocol methods and constructors. Of 475 names
shared with the ClojureScript inventory, 463 have implemented declarations.
Three more have same-name Suss implementations even though their upstream
declarations are excluded, namely `*ns*`, `find-ns` and `ns-name`.
The JVM-only inventory adds 97 adaptations out of 204 names. That gives
**563 of 679 names (82.9%)** with a public implementation. This measures
names. It does not guarantee every arity, host class or edge case.

The remaining 116 names include several different kinds of limitations.

* Portable omissions include `read+string`, `char-name-string`,
  `char-escape-string`, `default-data-readers` and `ns-map`.
* Other names require a platform capability or a different execution
  model. Examples include `file-seq`, `time`, `pmap` and `locking`.
* JVM-specific names include class and classpath operations, proxy
  generation, Java stream conversions and concrete vector classes.
  Review each entry below for its alternative.
