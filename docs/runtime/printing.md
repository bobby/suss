# Printing options

The printer's dynamic options follow Clojure's `clojure/core_print.clj`
(#302). They apply to `pr-str`, `prn-str`, `print-str`, `println-str` and to
`str` of a collection, in both phases and in AOT components. `str` of a
vector, list, map or set prints it as Clojure's `toString` does, under the
current options. `str` of a lazy seq or a queue also prints its items, where
Clojure gives the object's class and hash. String formatting and pure libraries require no host output imports.

| Option | Root | Behaviour |
| --- | --- | --- |
| `*print-length*` | nil | Items of each collection before `...`. |
| `*print-level*` | nil | Collection depth before `#`. |
| `*print-meta*` | false | Prints metadata as `^m` before a value. |
| `*print-readably*` | true | Strings and characters print as literals. |
| `*print-namespace-maps*` | false | A map whose keys share a namespace prints as `#:ns{...}`. |
| `*print-dup*` | false | Prints values so they read back as they are. |
| `*verbose-defrecords*` | false | Under `*print-dup*`, records print as maps. |
| `*flush-on-newline*` | true | Flush the bound writer after `prn` and `println`. |

## `*err*`

`*err*` is Clojure's standard error writer. Bind `*out*` to it to print there:

```clojure
(binding [*out* *err*]
  (println "warning"))
```

It writes to standard error in commands, scripts, `suss -e` and the REPL. nREPL
sends it as `err`. Other components have no error stream, so writing to `*err*`
in one throws "No error stream is installed".

## Length and level

- **Logical false** for `*print-length*` or `*print-level*` means no limit,
  and `*print-dup*` turns both off.
- **Every collection** counts as one level and limits its own items: vectors,
  lists, seqs, maps, sets, queues and records. A map's entries
  are not levels or items of their own, so
  `(binding [*print-level* 1] (pr-str {:a [1]}))` is `"{:a #}"`.
- **Atoms** such as numbers, strings and keywords print at any level.
- **Numbers** print as Clojure's do (#335): a long as its digits, a double in
  Java's `Double.toString` format (`1.0`, `-0.0`, `0.001`, `1.0E7`,
  `1.0E-4`, `4.9E-324`), and `##NaN`, `##Inf` and `##-Inf` under `pr`. `str`
  prints doubles the same way, with `NaN`, `Infinity` and `-Infinity`.
- **Records:** as in Clojure, the record's name is written before the level
  check, so a record below the level prints as `#user.R#`.
- **Metadata** prints at the level of the value it belongs to.

## Lazy seqs

Printing realizes a seq only as far as Clojure's printer does. Each step
takes the next element before printing the current one, as Clojure's
`[x & xs]` destructuring does. So under `*print-length*` n, an unchunked seq
is realized to n + 2 elements, and a seq hidden by `*print-level*` is not
realized at all. A chunked seq is realized a chunk at a time, as in Clojure.
An infinite seq prints under either option.

## Metadata

Metadata prints under `*print-dup*`, or under `*print-meta*` when printing
readably, so `print-str` and `println-str` never print it.

- Empty metadata prints nothing.
- Metadata that is only a `:tag` prints as a type hint: `^long x`.
- A keyword `:type` is `print-method`'s dispatch value in Clojure, so it is
  removed before printing: `^{:type :t :a 1} [1]` prints as `^{:a 1} [1]`.
- Output printed with `*print-meta*` reads back with `read-string`
  (`docs/runtime/read-string.md`) to equal values with equal metadata.

## `*print-dup*`

`*print-dup*` prints every value without length or level limits, prints
metadata, and prints strings readably, as Clojure does.

- A record prints by its values, as `#user.R[1, 2]`, which `read-string`
  constructs with the record's positional factory. With
  `*verbose-defrecords*`, it prints as a map, `#user.R{:a 1, :b 2}`.
- Clojure prints some values as `#=(...)` constructor calls: array maps
  (including metadata maps, so Clojure prints `^#=(...) [1]`), sorted
  collections, functions and some boxed numbers. Suss never evaluates while
  reading, so it prints these as `print-method` would. Their output reads
  back to an equal value, but not necessarily of the same concrete type.
- A keyword `:type` is removed from printed metadata, as `print-method` does.
  Clojure's `print-dup` keeps it for records and for the values it prints as
  `#=(...)` forms.

## Values that are not data

Values that are not data print as Clojure's default `print-method` prints them
(#304), with the type names of [type names](type-names.md).

| Value | Prints as |
| --- | --- |
| A type value, such as `(type [])` | `suss.core.PersistentVector` |
| A `deftype` value, a transient, a `reify` | `#object[my_ns.T 0x1f "my_ns.T@1f"]` |
| A reference: an atom or `reduced` value | `#object[suss.core.Atom 0x2 {:status :ready, :val 1}]` |
| A packed primitive array, such as `(long-array 1)` | `#object["[J" 0x3 "[J@3"]`, as Clojure prints a Java array ([packed arrays](packed-arrays.md)) |
| An `ex-info` | `#error {:cause "x" :data {} :via [...] :trace []}`, on several lines |

- **Objects:** `#object[`, the type's name, `0x` and the identity hash in
  hexadecimal, then `pr` of the object's `str`. A type's own `toString` gives
  the string, otherwise it is `Name@hex` with the object's `hash`, as Clojure's
  `Object/toString`.
- **References** print their state as Clojure's `deref-as-map` does. The
  state is a map, so `*print-length*` and `*print-level*` apply to it. An
  unrealized `delay`, `future` or `promise` prints `:status :pending`, and a
  delay whose body threw prints `:status :failed`.
- **Errors:** an `ex-info` prints as Clojure's `print-throwable`: the root
  cause's message and data, then one `:via` entry per cause.
- **Metadata** prints before the object under `*print-meta*`, as in Clojure.
- **Reading back:** `read-string` rejects these forms with "No reader
  function for tag object" (or `error`), as Clojure's reader does.

Differences from Clojure:

- The hash after `0x` is Suss's identity hash, a small number assigned in
  order, not the JVM's `identityHashCode`.
- Core's collection, reference, symbol and keyword types are named
  `suss.core.X`, not `clojure.lang.X`.
- `#error` has no `:at` entries and `:trace` is always `[]`, because Suss
  keeps no stack traces. The `:type` of an error other than `ex-info` is
  `Exception`, where Clojure names a class such as
  `java.lang.ArithmeticException`.
- Functions print as `#object[name]`, or `#object[Function]` without a name.
  Suss has no `#js` literals or `js-obj`.
- Under `*print-dup*`, Clojure prints a type value as `#=name` and has no
  `print-dup` method for other objects, references or errors, so printing them
  throws. Suss prints them as `pr-str` does.
- `str` of an `ex-info` is `suss.core.ExceptionInfo: x {}`, where Clojure's is
  `clojure.lang.ExceptionInfo: x {}`.
- Functions have no type yet, so `(type inc)` throws
  ([type names](type-names.md)).

## `print-method` and `print-dup`

`print-method` and `print-dup` are Clojure's multimethods (#302), built on
Suss's multimethods ([multimethods](multimethods.md)). Each printer prints
each value as Clojure's `pr-on` does: with `print-dup` under `*print-dup*`,
and otherwise with `print-method`, which dispatches on a keyword `:type` in
the value's metadata, or else on its `type`.

```clojure
(deftype Point [x y])
(defmethod print-method Point [p w]
  (.write w "#point ")
  (print-method [(.-x p) (.-y p)] w))
(pr-str [(Point. 1 2)])                           ;=> "[#point [1 2]]"
(binding [*print-length* 1] (pr-str (Point. 1 2))) ;=> "#point [1 ...]"
```

- **Methods** take the value and a writer, and write with `.write`, as with
  a `java.io.Writer`; the writer also has `.append` and `.flush`. `.write`
  takes a string (Suss's characters are strings), not a code point, a
  character array, or an offset and length, which are ignored.
- **Options:** a method reads the options from the dynamic vars, as in
  Clojure. A collection it prints with `print-method` is one level deeper
  and limited by `*print-length*`. A method prints no metadata unless it
  does so itself, for example with `print-simple`.
- **Records and types:** a method for a record's or a `deftype`'s type
  replaces its printer, including under `*print-meta*`.
- **Under `*print-dup*`,** a value prints with its type's `print-dup` method.
  Without one, it prints with `print-method`, as Clojure's `print-dup`
  methods for vectors, maps, sets, seqs, symbols, strings, keywords, numbers,
  booleans and `nil` do. A record without one prints by its values, as
  Clojure's `print-dup` for records does.
- **A keyword `:type`** with no method of its own goes to the `:default`
  method, which, as in Clojure, prints the value without its `:type`. With no
  `:default` method either, printing throws "No method in multimethod
  'print-method' for dispatch value: :t".
- **`print-simple`** prints the value's metadata, as the printer does, and
  then its `str`.
- **`remove-method`** of a type's method restores its built-in printer.
- **`IPrintWithWriter`**, ClojureScript's printing protocol, still works: a
  `deftype` that implements it, or a record extended with it after its
  `defrecord`, prints with it when its type has no `print-method` method. A
  record's inline `IPrintWithWriter` is replaced by the generated printer.
  Printers that call `pr-sequential-writer` or `pr-writer` observe the
  options.
- **Every phase and target:** methods apply in the Runtime and Macro phases
  and in AOT components, and add no import (spec §8).

The built-in printer prints every value that has no method, as Clojure's
methods for its own types and `Object` do. Differences from Clojure:

- Suss's types have no supertypes, so a method applies only to its own type,
  never to a subtype or an interface. Core types have no methods of their
  own in either table: `(methods print-method)` and `(methods print-dup)`
  each hold only a built-in `:default` until a program adds a method. Their
  tables are array maps until they hold more than eight methods, where
  Clojure's are hash maps, so `methods` lists a few methods in the order they
  were added.
- A type's value reaches a user's `:default` method only when a method calls
  `print-method` for it directly; the printers use the built-in printer, as
  Clojure's `Object` method does.
- Clojure's `print-dup` has no `:default` and methods only for its own types,
  so a `deftype` with no `print-dup` method throws under `*print-dup*`. Suss
  prints it with `print-method`, and a `print-dup` method can call
  `print-dup` for any value. A user's `print-dup` `:default` method is used
  only by direct calls, as for `print-method`.
- Suss can't take the type of a function, or of a core, `deftype` or
  `defrecord` type, yet ([type names](type-names.md)), so they dispatch to `:default` and the
  printers print them as built in. Clojure dispatches on their classes.
- Removing `:default` leaves core types without a method for direct calls,
  so a method that calls `print-method` for a number then throws "No method";
  in Clojure, its own types keep their methods.
- `suss.async` futures and streams always print their state, such as
  `#<future pending>`, and ignore a `print-method` for their type. A core
  `future` prints as an object with its status and value, as in Clojure.

## Not yet supported

- **Non-numeric limits:** binding `*print-length*` or `*print-level*` to a
  string has no effect, where Clojure throws.

## Writing to a stream

`pr` and `prn` honor the active readable-printing options. `print` and
`println` bind `*print-readably*` to false. All four functions separate
arguments with a space and return nil. `prn` and `println` end the line and
call `flush` when `*flush-on-newline*` is true. Calling `newline` directly
writes just a line feed. Explicit `flush` works independently of the flag.

```clojure
(binding [*print-length* 2]
  (println "items" [1 2 3])) ; items [1 2 ...]
```

Bind `*out*` to a Suss `IWriter` to redirect writes and flushes. The default
writer passes strings to `*print-fn*`. It sends an empty string to drain the
sink. A false return signals an output error. The CLI installs stdout for
scripts, expressions and the interactive Runtime, including after reset.
Embedders can grant this with `Session::inherit_stdio`, and pass it on to
macros with `CompiledMacros::print_with`. No host sink is installed
automatically in library components. Writing there requires a binding,
otherwise it raises a catchable error.

A macro prints when it is expanded, to the output of the program, REPL or
nREPL client that expands it. A `binding` of `*out*` around the macro call has
no effect on it, as in Clojure. `suss compile` and `suss check` send what
macros print to standard error. A build that reuses its cached result expands
nothing, so nothing is printed. When macros use a definition or a library of the
program, Suss [evaluates it again](namespace-local-macros.md) for them. What it
prints then is dropped, as the program prints it too.

[Command components](compiled-official-command.md) use the official CLI
output stream. A completed write has already drained the stream. Text is
encoded as UTF-8, with U+FFFD for isolated UTF-16 surrogates.

## Implementation

`pr-sequential-writer`, `print-meta?`, `pr-writer`, `pr-writer-impl`,
`pr-str*` and `StringBufferWriter` are imported from the pinned
ClojureScript source with patches that follow Clojure's printer
(`docs/compatibility/patches/printing-*.json`). Records print through
`pr-record-writer` in core's appendix
(`docs/compatibility/bootstrap/exact-integers.sus`), which the generated
`defrecord` printer calls; it takes the record's name from its type. The
printers of values that are not data (`pr-tagged-object`, `deref-as-map` and
`pr-throwable`) are there too, with `print-method`, `print-dup`,
`print-simple` and `print-method-for`, which chooses the method `pr-writer`
calls. `*flush-on-newline*` is imported unchanged.

The tests are in `crates/suss-cli/tests/printer_options.rs` and
`crates/suss-cli/tests/object_printing.rs`.
