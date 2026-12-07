;; date-ms makes a date from epoch milliseconds: java.util.Date on JVM Clojure,
;; which takes a long, and the core date in Suss. rootobj is the Suss root
;; object, which hashes to 0.
(def date-ms (fn [ms] #?(:clj (java.util.Date. (long ms)) :suss (suss.core/date-from-ms ms))))
#?(:suss (def rootobj (fn [] (suss.core/root-obj))))
