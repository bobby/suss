;; A seq that counts how apply walks it: first adds 10, rest 100, next 1.
(def seq-effects (atom 0))

#?(:clj
   (deftype ApplySeq [n]
     clojure.lang.ISeq
     (first [_] (swap! seq-effects + 10) n)
     (more [_] (swap! seq-effects + 100) (ApplySeq. (inc n)))
     (next [_] (swap! seq-effects + 1) (ApplySeq. (inc n)))
     (cons [this x] (clojure.lang.Cons. x this))
     clojure.lang.Seqable
     (seq [this] this)
     clojure.lang.IPersistentCollection
     (count [_] (throw (UnsupportedOperationException. "infinite")))
     (empty [_] ())
     (equiv [this other] (identical? this other)))
   :default
   (deftype ApplySeq [n]
     ISeqable
     (-seq [this] this)
     ISeq
     (-first [_] (swap! seq-effects + 10) n)
     (-rest [_] (swap! seq-effects + 100) (ApplySeq. (+ n 1)))
     INext
     (-next [_] (swap! seq-effects + 1) (ApplySeq. (+ n 1)))))
