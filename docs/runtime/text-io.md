# Text input and output

Text readers and writers work in both compiled phases and require no
component imports. Suss strings use UTF-16 indices.

```clojure
(require '[clojure.edn :as edn])
(with-in-str "header\r\n{:value 2} [3]"
  [(read-line) (edn/read) (read) (read {:eof :end} *in*)])
;; ["header" {:value 2} [3] :end]

(with-open [source (string-reader "a\rb\nc\r\n")
            dest (string-writer)]
  (binding [*out* dest] (doseq [line (line-seq source)] (println line)))
  (.toString dest))
;; "a\nb\nc\n"
```

## Reader contract

* `(string-reader text)` creates a cursor. `(with-in-str text & body)`
  binds a fresh cursor to `*in*` and closes it on exit. The default input
  is nil, and reading from it throws. Bind a source explicitly, even in a
  component with WASI imports. Macros have no input either.
* `(read-line)` reads from `*in*`. `(line-seq reader)` reads the first line
  immediately and the tail on demand. LF, CR and CRLF end a line. Empty
  lines yield an empty string and EOF yields nil. Consume a lazy tail
  inside the resource scope.
* `read` accepts `[]`, `[reader]`, `[opts reader]`, `[reader eof-error? eof-value]`
  and `[reader eof-error? eof-value recursive?]`. The last flag is accepted
  for shared call sites. Each call starts an independent form. Reader
  options follow [read-string](read-string.md), with `:eofthrow` selecting
  an EOF exception. The cursor advances through one form at a time.
* `clojure.edn/read` and `suss.edn/read` take `[]`, `[reader]` or
  `[opts reader]`. Both use the [data-only reader](read-string.md) and
  support `:readers`, `:default` and `:eof`. With either reader an absent
  form throws unless an EOF value is provided. An incomplete form is
  always an error. Discard the cursor after a parse error.

## Ownership

`(string-writer)` implements `IWriter`, including `-write` and `-flush`.
It also supports `.write`, `.append`, `.flush`, `.close` and `.toString`.
Closing either kind of text resource is idempotent. Reading, writing or
flushing after close throws. Its buffered output remains available.
`with-out-str` captures ordinary output. A `binding` of `*out*` borrows
its writer and leaves closing to the caller.

`(with-open [name expression ...] & body)` acquires in order and calls
`.close` in reverse order, including on early return, exceptions and
partial acquisition. Every completed acquisition gets cleanup even
if an inner close throws. A later cleanup exception can replace an earlier
failure. For WIT resource handles use `suss.resource/close!` or
`suss.async/call-with-task-scope` instead.

`(slurp source & opts)` consumes the remaining text and closes an in-memory
reader. `(spit sink content & opts)` writes `(str content)`, flushes and
closes an in-memory writer. Writes to a buffer always extend it.
Options are keyword pairs. The supported encoding is UTF-8. Files default
to replacement and accept `:append true`. Use a cursor for incremental
processing and a typed WIT stream for data too large to hold in memory.

## Granted files

Use [the filesystem world](../../examples/wasi/filesystem/deps.edn) with
the shown `descriptor` import names and require `[suss.io.wasi :as io]`.
Inside a `suss.async/future` with `await` imported as a macro, given an
open directory descriptor, use the following pattern.

```clojure
(let [file (io/path directory "notes.txt")]
  (await (spit file "λ\n" :append true))
  (await (slurp file)))
```

The path borrows its directory. Keep the directory alive until the task
finishes, then close it. The adapter opens and closes a fresh file for
each operation. These calls return tasks yielding a string or nil,
respectively for a read or a write. Open and transfer errors propagate
through the task. A write checks both the stream delivery and the WASI
completion before closing. This guarantees delivery, without a durable
storage sync. Reading buffers the octets across chunks before decoding.
Invalid UTF-8, overlong forms and unpaired surrogates are errors.

The CLI passes no directories by default. `--dir HOST::/data` grants
read-only access and `--dir-rw HOST::/data` permits mutation within
the directory. See the [example](../../examples/wasi/README.md).
A string alone grants no access. For Java File, URL or stream overloads
provide text, an explicit WASI path or a host adapter implementing
`ITextSource/-slurp` or `ITextSink/-spit`.
