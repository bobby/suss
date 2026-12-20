;; JVM Iterable and Seqable are independent, as are their Suss equivalents.
#?(:clj
   (do
     (defn only-iterable [xs]
       (reify java.lang.Iterable (iterator [_] (.iterator xs))))
     (defn only-seqable [calls]
       (reify clojure.lang.Seqable (seq [_] (swap! calls inc) (list 1 2)))))
   :default
   (do
     (defn only-iterable [xs]
       (reify IIterable (-iterator [_] (-iterator xs))))
     (defn only-seqable [calls]
       (reify ISeqable (-seq [_] (swap! calls inc) (list 1 2))))))
