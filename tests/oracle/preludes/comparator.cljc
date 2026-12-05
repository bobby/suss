;; Comparable probes for the comparator corpus (#597): compare calls a
;; Comparable's own method, and returns its result unchanged.
(deftype ComparatorProbe [value]
  Object
  (toString [_] (str value))
  #?(:clj Comparable :default IComparable)
  (#?(:clj compareTo :default -compare) [_ other] (- value other)))

(deftype ThrowingComparatorProbe []
  #?(:clj Comparable :default IComparable)
  (#?(:clj compareTo :default -compare) [_ other] (throw (ex-info "probe" {}))))
