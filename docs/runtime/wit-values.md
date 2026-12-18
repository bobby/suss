# WIT values and core collection operations

WIT lists enter source functions as owned persistent vectors. Ordinary core
operations apply to those values: `count`, `nth`, `conj`, `map`, `reduce` and
the usual equality and hashing contracts. For example:

```clojure
(defn ^:export append [xs x] (conj xs x))
```

```wit
export append: func(xs: list<char>, x: char) -> list<char>;
```

The canonical input buffers are copied into GC storage and released before
the source function executes. A value retained in an atom survives later calls
and GC independently of canonical memory reuse. Returned vectors are validated
against the selected WIT element schema and copied into owned canonical result
buffers; post-return releases those buffers. A numeric list result can also
come from its documented packed-array element type.

The [source contract](#choosing-a-source-contract) determines how tuples and records
appear. These shapes
compose with nested lists, options and results. WIT maps are
persistent maps and flags are keyword sets. A resource handle has identity, ownership and borrow
lifetimes; collection behavior on a host-backed resource requires an explicit
protocol implementation and a documented lifetime/error contract.

## Choosing a source contract

Require `suss.wit.v2` in the leading `ns` of a selected AOT source root. This
selects one contract for the entire component, including its dependencies,
sync and async imports and exports, and future and stream payloads. Require
`suss.result` where you use the Result API. These namespaces come from the
selected WIT world. In v2, their types and functions can be used as
values, but their bindings are reserved. Replacing them with `def`, `set!`,
`binding` or `with-redefs`, or requesting a mutable Var with `#'` or `var`,
is a compile error.

Omit the v2 require to keep the original v1 contract during migration.
A require in a transitive dependency alone cannot select v2.

```clojure
(ns app (:require [suss.wit.v2 :as wit] [suss.result :as result]))
```

There is no runtime shape guessing. Both versions use the same canonical WIT
encoding. Rebuild all the Suss callers in a component together. An independent
WIT peer can keep using its existing bindings.

| WIT | v1 | v2 |
| --- | --- | --- |
| `record user { id: u64, enabled: option<bool> }` | `{:id 42 :enabled [:some false]}` | `(wit/->User 42 false)` |
| `tuple<u64,string>` | `[id name]` | `(list id name)` |
| `option<bool>` | `[:none]`, `[:some false]` | `nil`, `false` |
| `option<option<bool>>` | `[:some [:none]]`, `[:some [:some false]]` | `(wit/present nil)`, `(wit/present false)` |
| `result<u64,string>` | `[:ok n]`, `[:err s]` | `(result/ok n)`, `(result/err s)` |
| `result` | `[:ok]`, `[:err]` | `(result/ok)`, `(result/err)` |

### Records and tuples

Generate one `defrecord` per reachable declaration. An alias resolves to the
original type. Convert the WIT name to upper camel case by capitalizing the
first letter of each hyphen-separated part. Keep field names as unqualified
keywords with their original spelling, even for `:nil`, `:true` and `:false`.
The positional constructor follows declaration order. Use the map constructor
for explicit projection.

```clojure
(defn public-user [app-data]
  (let [fields (select-keys app-data [:id :enabled])]
    (when-not (contains? fields :id)
      (throw (ex-info "Missing id" {})))
    ;; Check contains? before construction if omission means use a default.
    (wit/map->User fields)))
```

`map->User` fills an omitted field with nil. Omitting `:enabled` and supplying
nil both encode absence, while false encodes a present boolean. Validate
required fields before construction when omission has application meaning.
The boundary requires an instance of the exact declared record with exactly
the declared keys and valid values. An extension key, a plain map or a
different record with the same fields fails. Keyword lookup, map
destructuring, `assoc` and record hashing work as usual. Record equality
includes nominal identity.

If declarations share a generated name, or the name is `Present`, qualify the
name as `Class__owner__wit-name`. The owner is the versioned WIT interface
identifier, `interface-<key>` for an inline interface or `world-<name>`. Encode punctuation
other than hyphens as an underscore followed by the lowercase hex byte.
For example, the constructor for a colliding `row` from
`test:model/data@1.0.0` is `wit/->Row__test_3amodel_2fdata_401_2e0_2e0__row`.

A tuple lifts to a persistent list. Write `'(42 "Alice")` for a literal and
`(list id name)` for expressions. Each expression runs once from left to
right. Positional destructuring still works. Use `list?` to check the type
because a vector can be sequentially equal. `conj` adds to the front. Rebuild
a tuple with `list` to change a field, preserving the exact arity. Variable
and fixed WIT lists keep vector semantics and supported packed-array inputs.
Map entries, variant tags and endpoint operation vectors also keep their
existing shapes.

### Absence and failure

Use `if-some` for a presence test. `if-let` takes its else branch for both
nil and false. Zero, empty strings and empty collections are present. Wrap
a present payload exactly when the resolved payload type is itself an
option. Apply the rule independently at each level, even when the inner
value is false. `wit/present?` recognizes the nominal wrapper and `wit/value`
extracts its payload. A triple option over bool has five values.

```clojure
nil
(wit/present nil)
(wit/present (wit/present nil))
(wit/present (wit/present false))
(wit/present (wit/present true))
```

Replace tag checks with `result/ok?`, `result/err?` or `result/result?`.
Both cases are truthy. `result/value` accepts either case and returns nil for
an empty arm. `result/payload?` distinguishes an empty arm from a nil payload.
`result/match` invokes only the selected function with zero or one argument
as declared. Equality and hashing include case, arity and payload. Printed
forms such as `#suss.result.Err[nil]` are diagnostic. Application vectors,
including values like `[:err "data"]` inside an Ok, retain their meaning.

```clojure
(result/match (result/ok 42) inc (fn [message] (count message))) ; 43
(try
  (result/unwrap! (result/err {:code 7}))
  (catch :default e (:error (ex-data e)))) ; {:code 7}
```

`unwrap!` returns the success payload or nil for a payloadless success.
On Err it throws `ex-info` with `:type :suss.result/error`, the original
payload under `:error` and the complete Err under `:result`. Ordinary catches,
`finally` and resource scopes apply. Returning Err alone never throws,
cancels a task or signals EOF. Transport traps still retire the Store.
See the [future](wit-futures.md) and [stream](wit-streams.md) peer limits.

## Unicode scalar values

WIT `char` carries one Unicode scalar. Suss represents it as an ordinary string
with one UTF-16 unit for a BMP scalar or two units for an astral scalar. Thus
`count` of an incoming astral `char` is two. NUL and Unicode noncharacters are
valid scalars. Empty strings, multiple scalars and unpaired surrogates cannot
leave through a `char` result. They raise a language boundary exception naming
the export. The conversion uses GC storage directly and needs no canonical
linear-memory buffer for a scalar `char`.

`option<char>` follows the selected option contract and
`list<char>` uses a persistent vector of these strings. The canonical option
payload and list element are four-byte scalar values, independently of UTF-16
source indexing. The public source `char` coercion still has its separate
[Clojure overload contract](character-coercion.md).

## Indirect argument records

Above the canonical ABI's sixteen flattened argument fields, an exported
function receives a pointer to its argument record. Record offsets and size
come from the pinned `wit-parser::SizeAlign`, including option alignment and
padding. The adapter reads the fields into typed locals and uses the same
scalar, string, list and option conversions as a direct signature. After
copying all values, it releases nested transfer buffers and the argument record
before calling source code. Non-suspending canonical async exports forward the
same record to that adapter before reporting completion.

The focused regressions are `portable_aot_wit_char` and
`portable_aot_wit_indirect`. Their commands, raw observations and limitations
are retained under `results/m5-wit-adapters/`. Full generic imports, resources and async suspension have separate acceptance requirements;
these scalar and argument conversions do not establish those capabilities.

## Public interface type identities

An exported interface includes its named aliases of supported value types.
Primitive aliases receive a named type index; list and option aliases retain
one shared resolved definition. Function signatures reference those same types.
Versioned interface names and selected aliases keep their normal mapping paths
and implements annotations. A public type alias does not enable an unsupported
underlying boundary shape.

## Recursive data values

In v1, tuple fields are native vector elements and record fields are map entries with
keyword keys. General options and results use `[:none]`, `[:some value]`,
`[:ok]`/`[:ok value]` and `[:err]`/`[:err value]`, preserving payloadless cases
and false values. These shapes compose recursively, including lists of records
and nested options. Source functions can retain incoming values across calls
and GC because their storage is owned by the guest.

The generated result projector checks complete product shapes, record keys,
case tags, payload arity and scalar leaves before allocating canonical output
buffers. Tuple/record fields and mixed variant payloads use the pinned upstream
layout and bit-preserving flat joins. Argument records and non-suspending async
results above the flat-field limits use indirect pointers. Empty tuples and
records are rejected before source macros because the pinned component
validator does not admit zero-field canonical products.

The executing controls are in `portable_aot_wit_composites`. They do not certify
arbitrary imported callbacks, resource lifetimes or cancellation cleanup.

## Nominal values, maps and fixed-length lists

Enums are ordinary keywords. Flags are persistent keyword sets, so `conj`,
`disj`, `contains?`, equality and the other set functions apply. General variants
use `[:case]` or `[:case payload]` with the declared case keyword. Unknown enum
values, flag names, variant tags or payload arities are rejected.

WIT maps are persistent maps. The adapter uses sequential `assoc` for incoming
entries, so duplicate keys keep the last value. Returned map iteration order is
unspecified. Fixed-length lists are persistent vectors with the declared length
checked at the boundary. The pinned canonical ABI admits one through32 flags
and nonempty fixed-length lists; unsupported declarations fail before source
macros. Hosts must enable their pinned engine's map and fixed-length-list
features; the shipped CLI does so.

Numeric lists also accept their documented packed-array element kinds inside
records, tuples, lists and variants. Copies preserve bits: for example, a byte
array containing `-1` leaves a `list<u8>` boundary as255. Arrays of another
primitive kind and user object arrays are rejected. Output projection and leaf
validation precede canonical output allocation.

Root function signatures publish nominal value types before defining their
parents and functions, using the newly exported type identities. Declared root
alias names are retained; a name collision appends `-value` until unique.
Nominal dependencies reached through root aliases also receive public names.
Interface exports retain their declared named types and versioned instance
names. These types add no implicit host capabilities.

The executing controls are `portable_aot_wit_value_shapes`, including
malformed-result checks, core redefinitions and10,000 nested calls constrained
to one64KiB transfer-memory page. Arbitrary imported functions, resource scopes,
[typed future transfers](wit-futures.md), stream scheduling and [error context lifetimes](wit-error-contexts.md)
have separate adapters and ownership rules.
