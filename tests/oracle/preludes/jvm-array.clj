;; Suss keeps ClojureScript's `array` and its `make-array` signatures,
;; `(make-array n)` and `(make-array type n & dims)`, whose type is ignored.
;; On the JVM they are Object arrays.
(ns oracle.jvm-array (:refer-clojure :exclude [make-array]))
(defn array [& xs] (object-array (or xs [])))
(defn make-array
  ([n] (clojure.core/make-array Object n))
  ([t n] (clojure.core/make-array Object n))
  ([t n & dims] (apply clojure.core/make-array Object n dims)))
