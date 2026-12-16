# Runtime field and member storage

A source instance stores its declared fields in an array indexed by its type
descriptor. The descriptor supplies the schema, identity and method table.
[Named fields and type members](named-properties.md) describes the supported
source operations. The compiler also uses descriptor identity for scalar and
array classes so that `type` and `instance?` can recognize those values without
a callable primitive constructor.

[Native dispatch](native-protocols.md) stores implementations in a compact
table on the protocol function, indexed by receiver kind. This keeps the
implementation alive for the lifetime of the function. Internal dispatch
capabilities are checked by identity. They are inaccessible through string
property names. There is no fallback to a prototype chain.

The bootstrap exposes `Object` as a nominal class tag for hierarchy operations.
For example, `(descendants Object)` rejects the class argument. Direct
construction of this built-in is restricted to core. Suss does not model
the JVM's universal superclass or JavaScript's inherited `valueOf`.

The runtime reserves a private sentinel for unbound cells and failed fast
paths. A fast path falls back to the source implementation on a miss.
Omitted fields and missing lookup values return nil. There is no source
literal, global or predicate for JavaScript undefined.
