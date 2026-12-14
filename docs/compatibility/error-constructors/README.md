# Exception construction

Use `(Exception.)`, `(Exception. message)` or `(Exception. message cause)`.
The message is a string or nil. The cause is an exception or nil.
Use `ex-message`, `ex-data` and `ex-cause` to inspect thrown values.
The runtime currently uses the same exception class for `Throwable` and
`Exception`. It does not model the JVM class hierarchy.

Run `python3 scripts/oracle.py record error-constructor` to regenerate the
JVM Clojure observations. The Rust reader executes them in both phases.
The original source, license and evidence here document the former
ClojureScript adapter and do not define the language contract.
