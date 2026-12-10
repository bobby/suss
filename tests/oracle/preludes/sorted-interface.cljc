;; A probe type for the Suss-only cases: it implements ISorted and IComparable,
;; ClojureScript's sorted protocols, which Suss keeps, and appends a digit to a
;; trace for each operand and call.
#?(:suss (def sorted-interface-trace (array 0)))
#?(:suss (def sorted-interface-mark
  (fn [digit value]
    (aset sorted-interface-trace 0 (+ (* 10 (aget sorted-interface-trace 0)) digit))
    value)))
#?(:suss (def sorted-interface-comparator (fn [x y] (- x y))))
#?(:suss (deftype SortedInterfaceProbe [value comparator]
  suss.core/ISorted
  (-sorted-seq [this ascending?]
    (sorted-interface-mark 4 (if ascending? value (- 0 value))))
  (-sorted-seq-from [this k ascending?]
    (sorted-interface-mark 4 (if ascending? (+ value k) (- value k))))
  (-entry-key [this entry]
    (sorted-interface-mark 4 (+ value entry)))
  (-comparator [this]
    (sorted-interface-mark 4 comparator))
  suss.core/IComparable
  (-compare [this other]
    (sorted-interface-mark 4 (comparator value other)))))
#?(:suss (def sorted-interface-probe (SortedInterfaceProbe. 17 sorted-interface-comparator)))
#?(:suss (def saved-sorted-seq suss.core/-sorted-seq))
#?(:suss (def saved-sorted-from suss.core/-sorted-seq-from))
#?(:suss (def saved-entry-key suss.core/-entry-key))
#?(:suss (def saved-comparator suss.core/-comparator))
#?(:suss (def saved-compare suss.core/-compare))
#?(:suss (deftype UnsortedInterfaceProbe [value comparator]))
#?(:suss (def unsorted-interface-probe (UnsortedInterfaceProbe. 17 sorted-interface-comparator)))
#?(:suss (def saved-sorted-protocol suss.core/ISorted))
#?(:suss (def saved-comparable-protocol suss.core/IComparable))
