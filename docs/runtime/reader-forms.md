# Portable reader-form boundary

`suss_reader::forms` introduces source syntax for the replacement pipeline.
It is separate from the prototype `Edn` runtime/evaluator representation.
`read_forms` returns `Form { span, metadata, kind }`:

- Spans are byte ranges in the original UTF-8 source, excluding padding. Nested
  forms and metadata retain individual locations. A metadata-bearing target's
  span includes its prefixes; generated quote/deref symbols locate their prefix.
- Every ordinary numeric value is binary64, including rounded integer literals,
  exponent syntax, infinities, NaN and signed floating zero. Decimal, hexadecimal,
  leading-zero octal and radix syntax are supported. The pinned reader spells
  integer `-0` as positive zero; `-0.0` and `-0e0` retain negative zero.
- Strings contain UTF-16 units. Unicode escapes retain lone surrogates; a raw
  astral scalar becomes two units. Character literals become one-unit strings;
  surrogate character escapes and multi-unit character tokens fail explicitly.
- Lists, vectors, sets and maps retain entry order. Maps retain a flat syntax
  sequence until conditional selection checks pairing; they are not runtime maps.
- Metadata prefixes remain separate syntax, in source order. They are not runtime
  metadata and do not add a symbol to a function's argument/declaration sequence.
- Conditional feature/body forms remain a flat ordered syntax sequence; pairing
  waits for prefixes/discards to find their retained targets within that sequence.
  `resolve_conditionals` selects the
  first `:suss` or `:default` clause where encountered, recursively, and
  skips unselected bodies as syntax without selecting their nested conditionals.
  Suss claims neither `:cljs` nor `:clj`, in any file, as ADR-0003 decides (#334):
  a `:cljs` branch assumes JavaScript numbers and interop, and `:clj` the JVM.
  It removes unmatched forms. Selection happens before map entry pairing and before
  reader prefixes find their retained targets. Metadata applies to the selected
  target, or the next retained target after an unmatched conditional; scalar
  targets and missing targets fail with located diagnostics.

Comments, commas, quote/syntax-quote/unquote/deref/var-quote, sets and discard are
recognized. Quote/deref/var-quote and related syntax prefixes remain `Kind::Prefix`
with operator/target spans until selection lowers them to lists. A discard whose
target depends on conditional selection remains `Kind::Discard` until selection;
ordinary discards are removed while reading. Prefix target lookup stays within
its containing sequence; it never crosses a collection or enclosing conditional
boundary.
Both raw syntax and synthesized prefix nesting are bounded to 64 forms for
ordinary thread-stack safety.
Unsupported dispatch and splicing conditionals return located errors.

Numbers follow Clojure 1.12's numeric grammar: decimal, hexadecimal (`0x1F`),
octal (`017` is 15), radix (`36rZ`), ratios, the `N` and `M` suffixes, doubles
(`1.`, `1e3`) and `##Inf`, `##-Inf`, `##NaN` (#333). An integer in the long
range reads as a long, `Kind::Long` (#335), and every double as a double,
`Kind::Number`. As in Clojure, a ratio whose terms are both longs and that
reduces to an integer is that long (`4/2` is 2), while a term beyond the long
range makes the result a BigInt (`36893488147419103232/8`). Any other literal,
such as `1/3`, `1N`, `1.5M` or `9223372036854775808`, reads as a `Kind::Exact`
form holding its Clojure value (a reduced ratio, an integer marked BigInt or
not, or a BigDecimal's unscaled integer and scale). The compiler lowers those
fields into exact runtime values, including quoted data and `case` constants;
no binary64 conversion or unsupported-numeric placeholder is involved. A
reader-conditional branch that is not selected, or a form dropped with `#_`,
still validates its numeric syntax. A malformed literal, such as `1/0` ("Divide by zero"),
`1/2N`, `08`, `02r1` or a BigDecimal whose scale doesn't fit 32 bits
("Decimal exponent out of range"), fails there. As in Clojure, a radix
integer's trailing `N` or `M` is a digit, so `36rN` is 23 and `2r1N` is
malformed.

Tooling EDN (`suss analyze`) carries BigInt, Ratio and BigDecimal directly,
printing tokens such as `1N`, `1/3` and `1.50M`. BigDecimal retains its unscaled
integer and signed 32-bit scale through native form conversion and source
emission. Compiled Runtime/Macro transport carries the same numeric fields;
macro arguments, results and syntax-quote templates use real numeric values.
The separate `#suss/biginteger "digits"` carrier preserves the BigInteger
projection's plain printing when emitted source would otherwise read as Long
or BigInt. See [tooling EDN](tooling-edn.md).

An auto-resolved keyword, `::name` or `::alias/name`, is
read as an `AutoKeyword` form; the compiler resolves it in the current namespace
or through that namespace's aliases before macros see it, as Clojure's reader
does, and an unknown alias is Clojure's "Invalid token" error (#30).

A namespaced map gives its namespace to each keyword or symbol key that has none:
`#:app{:id 1 :other/key 2 :_/label 3}` is `{:app/id 1 :other/key 2 :label 3}`.
`#::{…}` uses the current namespace and `#::alias{…}` an aliased one. A symbol
key that gets or loses a namespace loses its metadata, as in Clojure. The printer
writes such maps in full, because `*print-namespace-maps*` is false by default.

This is a bounded syntax foundation;
it does not promise all upstream reader syntax or numeric spellings.

The implementation is original Rust code; no upstream reader/core implementation
is copied into the shipped code. Observable scalar behavior was first checked
against the pinned ClojureScript compiler source at
`c4295f303100bbf5afac449242d30bca1126f1a1`, using its tools.reader 1.3.6
dependency. Since #597 the scalar corpus `tests/oracle/reader-cases.json` is
recorded on JVM Clojure by `scripts/oracle.py`. Its character literals print as
Suss-only one-unit strings, and `str` of each is checked against the JVM. The
JVM remains development-only.

Eleven reader tests check syntax, byte spans, metadata, ordering, rejection and
stack bounds. One `reader_runtime` test checks that the scalar corpus prints as
JVM Clojure's in both phases after GC; another transfers parsed values into the
generated ABI v1 runtime, inspects actual GC fields/units and forces collection.
`portable_pipeline` decodes the compiled double bits of a few scalars directly.
The initial surrogate regression failed against the old EDN path, and the first excessive-nesting test exposed an actual stack overflow;
both now pass with explicit results/diagnostics.

The dispatched PR review reproduced a token-termination regression against the
pinned tools.reader: apostrophes continue symbols and keywords, while an
apostrophe at the start of a form is quote syntax. The reader now distinguishes
these cases and preserves apostrophe as an octal-escape macro boundary. The
regression covers qualified/trailing-prime tokens, quote prefixes and character
rejection, without expanding the currently supported reader syntax.

## Integration still required

The legacy compiler, macro evaluator and component reader still use the old
`parse`/`parse_all` EDN API. No lossless form is converted through that API here:
such a conversion would lose surrogates, source spans or portable numeric meaning.
The [portable compiler bootstrap](portable-pipeline.md) now consumes these forms
in HIR and explicit control-flow IR and emits executing shared-ABI scalar/numeric
fragments. Namespace/phase resolution, general closure/call lowering and dynamic
checks remain integration work before switching AOT/REPL/macros through it.
Retire the old parser/runtime representation after the replacement meets its
acceptance tests. Namespace file resolution/ambiguity, aliases/refers/phases,
`cljs.core` binding aliasing, full syntax-quote expansion and splicing conditionals
remain M2-01 work. Full source compatibility remains unchanged: 9 differential
passing, 7 exact known failures, 0 skipped. The 14 passing reader observations
must not be counted as passing compiler observations or completed M2 acceptance.
