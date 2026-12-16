# Record iteration prerequisites

Complete pinned `not-empty` and `RecordIter` forms are retained with declaration
and packaged-file SHA-256 receipts and EPL notices. The import recipe selects both complete forms with hash-bound adaptations.
Generated artifacts are source evidence; bootstrap has been regenerated for this
source identity and native execution is verified below.

`RecordIter` preserves all five fields, mutable index, declared-field order,
index increment before lookup, MapEntry construction, short-circuit `hasNext`,
and extension iterator delegation. As in JVM Clojure, `remove` throws.
Execution must cover throwing lookup after index advancement, nil/false fields,
extension delegation, live dependencies and retained iterator storage after GC.
A map-backed fixture can establish this iterator algorithm but cannot establish
nominal record construction, equality, hashing, factories or persistence.

`nil-iter` depends on the full `reify` macro contract, including generated
metadata protocols and captures. Replacing it with a simplified named type
would omit behavior. The genuine `reify` compiler lowering now executes at the
integrated head, but `nil-iter` itself remains unimported in this checkpoint
and the complete `defrecord` helper graph remains required. No record
acceptance criterion is complete from this staging.

Since #597, `tests/oracle/record-iteration-cases.json` is checked by
`scripts/oracle.py`. Its prelude builds the iterator as `RecordIter` on Suss
and `clojure.lang.RecordIterator` on JVM Clojure, so twelve cases run against
the JVM, including the exception from `remove`. The two cases that redefine
`nth` or `-lookup` with `set!` pin Suss's own values. Native tests also check
mutation across fragments with only a host handle keeping the iterator alive
and inspect the caught error after GC in both phases.
