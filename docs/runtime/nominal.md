# Nominal types and protocols in progress

The replacement pipeline now lowers bounded `deftype`, `defprotocol`, `extend-type`,
`new`/dotted construction, `instance?` and `satisfies?` through verified HIR/IR and
shared ABI operations. This is original bootstrap/runtime code, not copied upstream
macro source or completed issue #11. Selected primitive/native fallback now has separate
[native protocol evidence](native-protocols.md). Arbitrary host classes/properties,
general field attributes, runtime metadata and compiled macro/core integration
remain unfinished. Scoped mutable fields have the bounded support described below.

User objects retain a Descriptor and field array in the existing ten-type prelude.
No per-source-type Wasm layout is generated. Descriptors retain schema names,
protocol tables and metadata, with diagnostic identities allocated per runtime
instance after seven error descriptors. Identity tests compare actual rooted
Descriptor references: equal numeric identities and equal layouts cannot forge a
matching type. Allocation rejects before the identity counter wraps.

A class value is a shared Invoke closure retaining its descriptor. Ordinary calls
return internal undefined, matching the pin's constructor-function behavior;
`new` and dotted calls construct objects separately. All operands evaluate once
in source order before checks. Source construction ignores extra arguments after
evaluating them and fills absent fields with internal undefined. Each generated
`->Type` function captures its class at definition time. A saved factory and
a saved class keep the original descriptor after a new type replaces the Var.

Undefined is an internal sentinel struct, distinct from source nil, false and true ([ABI v3](abi-v3.md)).
It is falsey, numerically coerces to NaN and string-coerces to `undefined`; source
nil still coerces to zero/`null`. Ordinary protocol-object calls also return
undefined. A `defprotocol` expression returns the protocol name as a symbol.
A bare fragment without Symbol returns the truthy protocol value. The scalar development transport categorizes undefined as nil-like,
like the pinned encoder, but downstream arithmetic/string/truthiness regressions
retain its different behavior. Compiler manifests then moved to `0.1.0+portable.2`
(now format 3, [type names](type-names.md)); earlier artifacts reject before initialization. The recursive ABI/version1,
pinned numeric helper bytes/dependencies and numeric stack global6 are unchanged.
New runtime globals append after that stack: identity counter, nominal error and
a rooted opaque protocol sentinel (diagnostic identity0).

Protocols are callable values retaining internal bundles of marker and
method keys. A user protocol declaration installs fresh keys. Replacing a
protocol therefore leaves instances of its previous definition outside the
new protocol. An extension of the same protocol updates the live descriptor
table, including for existing objects and dispatchers. The compiler keeps
the bootstrap keys stable across forward references.

`satisfies?` evaluates its protocol and receiver once, left to right. It
checks the marker in that protocol value, including through a local or alias.
A miss tries the same value's native implementation. The internal
`implements?` form checks only a directly named marker. The descriptor cache
is reserved for sites with a stable marker.

`extend-type` returns nil after installing the effects in source order.
Fixed overloads in `deftype` use separate method forms. Inline methods on
a type, record or reified object preserve the receiver and its fields
through `recur`. The operand count excludes the receiver. The first argument
of an ordinary extension function remains a parameter. Field reads occur
at the original use, including inside captured closures.

The compiler keeps shared binding and key creation in
`portable/hir/nominal.rs`. The adjacent `nominal/` modules handle schemas,
types, protocols and extensions. Runtime registration order is visible in
`runtime_abi/nominal.rs` and `runtime_abi/native_protocols.rs`. Their child
modules emit ABI operations on descriptors, field storage, method tables
and dispatch entries.

Internal schema, argument, field, bundle and table arrays are not portable persistent
collections. Schemas/field storage are copied at construction. Table updates check
keys, storage and method shape before effects; growth publishes after copying.
Negative/out-of-range field indices, bad schemas/tables, unknown constructors,
unsupported receivers and missing methods throw typed language errors. Generic
invocation preserves central arity checks. Runtime failures return to the prompt;
compile failures publish no staged bindings.

The original private primitives include descriptor/object construction and identity,
checked fields, class/protocol values, separate checked-storage and source constructor
factories, checked protocol keys, live method/marker updates, dispatcher construction
and guarded membership. The compiler records nominal operations with ordered value
operands, verified arities/types/indices and source spans. Public malformed HIR/IR
rejects before emission. Namespace aliases, lexical shadowing and phase identities
remain in the existing resolution pipeline.


`defprotocol` accepts a docstring and options before its methods. With
`:extend-via-metadata true`, a method is looked up in this order: an
implementation inside the value's own type, the function under the method's
qualified symbol in the value's metadata, and then an extension of the type. As
in Clojure, `satisfies?` ignores metadata and unknown options have no effect.
These methods don't use the call-site caches of direct-linked builds.
A type or record that implements a protocol inline cannot also be extended to it.

## Evidence and provenance

Pinned ClojureScript is `c4295f303100bbf5afac449242d30bca1126f1a1`; the primary semantic
sources are `src/main/clojure/cljs/core.cljc` at instance?1025–1032,
extend-type1668–1708, deftype1778–1851, defprotocol2041–2225 and satisfies?2253–2283,
plus native-satisfies? in `src/main/cljs/cljs/core.cljs`322 onward. The inventory and
review overlay retain exact source hashes. Upstream copyright/EPL notices remain in
that submodule and its LICENSE/epl-v10.html. These five original adaptations are
reviewed as in progress; no upstream form is copied/extracted or declared complete.
Reproducible extraction/patch records and full core license packaging remain M4 work.

Executing runtime tests use independently generated fragments and forced GC, including
forged identities, copied storage, live updates, retained captures and typed rejection.
Ten native nominal tests cover source forms, overloads, membership/redeclaration,
constructor aliases/arrows, effects, receiver anchoring, undefined coercion, marker
identity and compile-error atomicity. Public HIR/IR and phase/key guards have two
focused tests. The 245-case shared source corpus includes 35 nominal cases and executes
both pinned Node observations and independently decoded Suss fragments. These counts
are bounded evidence, not complete type/protocol/core or M2 acceptance. No PR readiness
is claimed before full baseline, independent review/fixes and exact-head CI.

## Scoped mutable fields

`deftype` recognizes pinned `:mutable`, `:unsynchronized-mutable` and
`:volatile-mutable` field metadata, including metadata maps. False/nil flags do
not make a field writable. Type tags are compile metadata, with no runtime value
restriction. Other field attributes remain explicitly unsupported.

Within a method or its nested closure, `set!` of a mutable field lowers to a
verified two-value nominal operation: the original physical receiver and the RHS.
The RHS evaluates once before the existing checked `object-field-set`, whose
return is the same assigned value. This uses the existing GC-owned field Args;
there is no new runtime helper, global registry, layout or ABI change. Aliases and
captured readers/setters retain the same owner. Receiver anchoring across `recur`
matches field reads. Lexical bindings/parameters shadow fields and remain
nonassignable; immutable fields reject before evaluation. Dynamic binding remains
restricted to global vars.

Pinned analyzer.cljc2727–2730 checks these three flags and rejects ordinary locals
and nonmutable fields; its deftype field metadata retention is at3624–3626.
`tests/oracle/mutable-field-cases.json` is listed in `scripts/oracle.py`'s
manifest (#597), and `portable_mutable_fields` checks it in both phases. Three of
its 32 cases run on JVM Clojure 1.12.6 and check `^:unsynchronized-mutable`,
`^:volatile-mutable` and an independent `:unsynchronized-mutable` flag. The
other 29 cover Suss's `^:mutable` marker and the nil value of an omitted
constructor field. JVM Clojure ignores that marker and rejects the assignment.
Additional native coverage retains a setter and reader
after clearing constructor and object globals. Compiler guards cover false/nil
flags, type-only hints, local shadowing, scope leakage and forged FieldSet HIR/IR.
Independent review adds exact primary cases for outer metadata precedence, truthy
zero flags, independent alternate flags and field-scope restoration after RHS
closures shadow the field name.
This original lowering copies no upstream form. Sequence/list/hash-cache support
still requires source imports and acceptance; issue #11 remains incomplete.
