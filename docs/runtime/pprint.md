# Pretty printing data

```clojure
(require '[clojure.pprint :as pp])
(pp/write {:a [1 2 3] :b 4} :right-margin 10 :stream nil)
;; "{:a\n [1 2 3],\n :b 4}"

(pp/print-table [:item :count] [{:item "books" :count 4}])
;; | :item | :count |
;; |-------+--------|
;; | books |      4 |
```

The printer measures bounded data, then keeps each logical block on one
line when it fits or breaks at its separators. Widths count UTF-16 units.
Long tokens can exceed the margin. Records print as maps. Metadata
follows `*print-meta*`. Set `:length` or `*print-length*` before printing
an infinite sequence. The printer needs one further element to determine
truncation and a chunked source can realize more. Limit nesting with
`:level` or `*print-level*`. Tables require finite rows.

## Public surface in Clojure 1.12.6

| Name | Supported usage |
| --- | --- |
| `pprint` | `[object]` or `[object writer]` writes a line and returns nil. |
| `write` | `[object & keyword-args]` accepts `:stream`, `:pretty`, `:right-margin`, `:length`, `:level` and `:dispatch`. Other options have no effect. A nil stream returns text. True uses `*out*`. An explicit [IWriter](text-io.md) is borrowed. |
| `pp` | `[]` pretty prints the last REPL result, `*1`. Ordinary REPL printing stays unchanged. |
| `print-table` | `[rows]` uses keys from the first row. `[keys rows]` sets column order. |
| `simple-dispatch` | `[object]` writes a data representation. This is a function. Use a custom dispatch function for special cases. |
| `write-out` | `[object]` prints with current options inside a custom dispatcher. |
| `with-pprint-dispatch` | `[function & body]` dynamically scopes a one-argument printer. The function writes to `*out*`. Use `simple-dispatch` for a subtree of ordinary data. |
| `set-pprint-dispatch` | `[function]` changes the root dispatcher. |
| `*print-pprint-dispatch*`, `*print-pretty*`, `*print-right-margin*` | Dynamic defaults are `simple-dispatch`, true and 72. |

```clojure
(pp/with-pprint-dispatch
  (fn [x] (if (keyword? x) (print (name x)) (pp/simple-dispatch x)))
  (pp/write :ready :stream nil))
;; "ready"
```

The remaining 15 JVM names are outside the data printer.

| Names | Alternative |
| --- | --- |
| `cl-format`, `formatter`, `formatter-out` | No Common Lisp directives are interpreted. Use core `format` for fixed fields, or compose `str`, `print` and `write`. |
| `code-dispatch` | Use data dispatch for forms or supply a printer for the source constructs you need. |
| `fresh-line`, `get-pretty-writer` | Use `newline` explicitly and pass a text writer. |
| `pprint-indent`, `pprint-logical-block`, `pprint-newline`, `pprint-tab`, `print-length-loop` | Use the automatic data layout, `print-table` or a bounded custom function with explicit padding and newlines. |
| `*print-base*`, `*print-radix*` | Convert numbers to the required base before output. |
| `*print-miser-width*`, `*print-suppress-namespaces*` | Set the margin explicitly. Use `name` when dropping qualification is appropriate. |
