# Strings in indexed sequences

The pinned `IndexedSeq` reads an array or a string through `aget` and `alength`, as ClojureScript's `aget` reads a string's UTF-16 units. Suss's `aget`, `aset`, `alength` and `aclone` read only arrays, as on the JVM, and throw for a string (#425).

Core therefore reads an `IndexedSeq`'s backing, and `array-reduce`'s, through two private helpers:

- `indexed-get` returns a string's one-unit substring at an index, or an array's element;
- `indexed-length` returns a string's UTF-16 length, or an array's length.

`(seq "😀")` is two one-unit strings: the lone surrogates `"\uD83D"` and `"\uDE00"`.

The fast paths of `list`, `vector` and `set` take an `IndexedSeq`'s backing directly only when it is an object array. A string's sequence takes the general path.

`crates/suss-cli/tests/portable_indexed_strings.rs` checks that the array functions reject strings. `portable_iteration.rs`, `portable_sequences.rs` and `portable_reduction.rs` cover string sequences.

## String methods

`(.length "a😀")` returns 3 UTF-16 units. `(.toUpperCase "Straße")` returns
`"STRASSE"`. The [uppercase tables](../compatibility/bootstrap/string-methods.sus)
use the locale-independent mapping from OpenJDK 21, including multi-character
expansions and supplementary characters. There is no ambient host locale.
Both methods evaluate their receiver once. A nil receiver, including a cleared
one-shot capture, produces a catchable language error. Ordinary objects still
dispatch to their own methods.

## Regular expressions

`re-matches` requires a full match. `re-find` searches for the first match.
A match returns the matched string, or a vector containing it and the captured
substrings in order. An unmatched optional group contributes nil. For example,
`(re-matches #"a(b+)(c)?" "abb")` yields `["abb" "bb" nil]`.

`re-seq` yields successive matches lazily and advances one UTF-16 unit after
an empty match. `re-pattern` accepts a pattern string or an existing Pattern.
`regexp?` recognizes Pattern values.

The [Suss interpreter](../compatibility/bootstrap/patterns.sus) supports
alternation, numbered captures, noncapturing groups, lookahead, atomic groups,
single-digit backreferences, character ranges, anchors, and greedy, reluctant
and possessive repetition. It consumes supplementary characters as single
scalars. Inline flags include `i`, `m`, `s`, `d` and `u`. The shorthand
classes for digits, whitespace and word characters use ASCII ranges.

The reader can admit more Java pattern syntax than this interpreter executes.
Unsupported groups and escapes, such as lookbehind, named groups and Unicode
property escapes, raise language errors. Nested character classes and class
intersections are unsupported. The matcher's nesting limit is 128 groups.
The Java matcher-object API and locale-specific case folding are outside this
surface. Ambiguous repetitions can exhaust the session work budget.
