# Object methods

A type declaration can group instance methods under `Object`. A dot call
evaluates the receiver, resolves its method and evaluates arguments once in
source order. Outside a method, `this-as` binds nil. A nested call restores the outer receiver on return or throw.

```clojure
(deftype Offset [n] Object (plus [this x] (+ n x)))
(.plus (Offset. 7) 3)
```

JVM Clojure requires an interface declaring custom methods. The
[comparison prelude](../../tests/oracle/preludes/object-method.cljc) declares
the interface on the JVM and groups the same methods under Object on Suss.
Run `python3 scripts/oracle.py record object-method` to regenerate results.

The implementation reference for the original Rust lowering is ClojureScript
core.cljc, adapt-obj-params and add-obj-methods at
c4295f303100bbf5afac449242d30bca1126f1a1. The pinned submodule retains
upstream copyright and EPL notices.
