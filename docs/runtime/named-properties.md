# Named fields and type members

`(.-value owner)` reads the declared field named `value`. A mutable field
can also be assigned with `(set! (.-value owner) replacement)`. Assignment
evaluates the owner before the new value. Field storage belongs to the
instance and is retained across garbage collection.

Built-in collection fields are private to core. The compiler permits reads
of selected static members such as `EMPTY`, `fromArray`, `fromArrays`,
`createWithCheck`, `createAsIfByAssoc` and `HASHMAP_THRESHOLD` on public
collection types. Core also uses the UTF-16 length of strings.

The [JVM comparison cases](../../tests/oracle/named-property-cases.json)
exercise field reads, evaluation order and retained values. Regenerate
them with `python3 scripts/oracle.py record named-property`.
