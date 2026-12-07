;; Prelude for the reduction-dispatch corpus: one source collection of each
;; kind that public reduce and reduce-kv dispatch on.
;; Case-shape guidance only: vendor/clojure-test-suite/upstream/test/clojure/core_test/reduce.cljc
;; at 95d4a9112cfc5fe6629be3d14bb99080ea00af2f (MPL-2.0; see
;; vendor/clojure-test-suite/upstream/LICENSE). That source separates Reduced
;; behavior from ordinary reduce arity guidance.
;; This file copies no upstream implementation or test body.
;; Neither PersistentHashSet nor PersistentQueue declares IReduce in Suss
;; core, so the set and queue cases reach the sequence fallback, not a
;; type-specific path.

#?(:clj (import '[clojure.lang PersistentArrayMap PersistentHashMap PersistentHashSet PersistentQueue]))

(def array-map-source
  (array-map :a 2 :b 3 :c 5 :d 7))
(def hamt-source
  (hash-map :a 1 :b 2 :c 3 :d 4 :e 5 :f 6 :g 7 :h 8 :i 9 :j 10))
(def array-map-empty (array-map))
(def hamt-empty (empty hamt-source))

(defrecord ReductionDispatchRecord [a b c])
(def record-source (->ReductionDispatchRecord 11 13 17))

(def queue-source
  (into #?(:suss (.-EMPTY PersistentQueue) :clj PersistentQueue/EMPTY) [1 2 3 4]))
(def set-source (set [1 2 3 4]))
