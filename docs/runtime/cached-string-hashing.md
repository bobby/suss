# String hashing

The retained `hash-string*` source computes the hash over UTF-16 code units.
It starts at zero, multiplies by 31 and adds the next code unit, using
32-bit arithmetic. No JavaScript object cache is needed. A property-like
string such as `"__proto__"` is just another sequence of code units.

The pinned implementation and adaptations are recorded in the
[core inventory](../compatibility/reviews.edn). The JVM observations and
separately qualified code-unit probes are in the
[string hash corpus](../../tests/oracle/string-hash-cases.json).
