;; Probe types for the Suss-only ci-reduce cases: they implement ClojureScript's
;; ICounted and IIndexed, which Suss keeps, and trace each call.
#?(:suss (deftype SortedIndexedProbe [values trace]
  ICounted
  (-count [_] (swap! trace conj :count) (count values))
  IIndexed
  (-nth [_ n] (swap! trace conj n) (nth values n))
  (-nth [_ n nf] (swap! trace conj n) (nth values n nf))))
#?(:suss (deftype SortedThrowingCount [trace]
  ICounted
  (-count [_] (swap! trace conj :count) (throw 73))
  IIndexed
  (-nth [_ n] (swap! trace conj n) 0)
  (-nth [_ n nf] (swap! trace conj n) nf)))
