# Native protocol dispatch

The portable bootstrap extends declared protocols to nil, Boolean, Number,
UTF-16 string, function and ordinary object receivers, with default fallback.

Dispatch evaluates receiver/arguments once before inspecting values. A direct
UserObject descriptor method has priority, followed by the current method var's
specific native implementation and then its default implementation. Missing methods
and wrong arities produce typed language errors, not Wasm traps. Nil and false have distinct receiver kinds.

Native implementations replace an entire function for one receiver kind, including
its fixed arities. Since runtime ABI 4 ([ADR-0004](../adr/0004-calling-convention.md)),
a protocol call selecting a native implementation calls it with exactly its
operands, so a count the implementation lacks throws Clojure's arity error.
ClojureScript's convention of filling missing parameters with undefined and
ignoring surplus operands is gone. Multiple-signature implementations retain
their exact signature dispatch. Their first argument is an ordinary function
parameter: recur may replace it. Nominal methods continue to anchor their implicit
receiver and store independent descriptor method slots.

Captured protocol method functions consult the current method cell for native
fallback tables. Replacing that var with an ordinary function removes its former
native table. Re-extending the replacement makes an old captured dispatcher call
the new implementation. Redeclaring defprotocol replaces its protocol/method
values and native tables; direct methods on existing nominal objects retain their
stable keys. Native membership reads the current protocol value after the existing
syntactic marker fast path. Native empty extension returns true, whereas a nominal
empty extension returns the opaque upstream marker.

## GC ownership and shared ABI

Shipped closure factories wrap the original environment in an existing UserObject
whose rooted descriptor identifies private property storage. Its field array owns
the original environment and a mutable array of native-kind/value pairs. Mutation
checks kinds/storage and copies a growing array before publication. No global
registry retains all replaced closures. The wrapper/table/implementations remain
reachable from their owning function and can be collected with it.

Since runtime ABI 4 the property storage is the closure's own `properties` field,
created on first use, and no call unwraps an environment. The ten-type recursive prelude,
ABI version, numeric helper and its stack/global indices remain unchanged. Only
one private descriptor global is appended after the earlier runtime globals.
Independent foreign closures with raw environments remain callable. Assigning
native properties to a foreign raw closure is an explicit unsupported boundary,
with a typed diagnostic; no lifetime-leaking side table is fabricated for it.

The compiler uses a private GlobalCell HIR/IR operand to retain the live method
cell without evaluating its current value during protocol construction. It records
ordered NativeMarker/NativeSet operations and grouped native implementation
functions. Source names and phase identities remain in the existing resolver.

## Primary sources and evidence

Pinned ClojureScript commit c4295f303100bbf5afac449242d30bca1126f1a1:
core.cljc1332 base-type,1477 base-assign-impls,2124–2147 expand-dyn,
and core.cljs322 native-satisfies?. Original generated runtime/macro bootstrap
code is Rust, with no copied upstream form or new shipped JVM/JS dependency.
The pinned submodule retains upstream copyright and EPL notices/licenses.

The [comparison prelude](../../tests/oracle/preludes/native-protocol.cljc)
uses platform-specific type names for equivalent dispatch targets. Run
`python3 scripts/oracle.py record native-protocol` to record dispatch
and membership with JVM Clojure. Rust tests also exercise Suss-specific
extension table replacement, error handling and captured dispatchers.
