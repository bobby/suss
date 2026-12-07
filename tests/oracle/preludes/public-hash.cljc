;; date-ms makes a date from epoch milliseconds: java.util.Date on JVM Clojure,
;; which takes a long, and the core date in Suss. The rest are Suss-only
;; helpers over the identity counter, the core error constructor and the root
;; object.
(def date-ms (fn [ms] #?(:clj (java.util.Date. (long ms)) :suss (suss.core/date-from-ms ms))))
#?(:suss (do (def uid (fn [x] (suss.bootstrap/identity-uid x)))
             (def error (fn [message] (suss.bootstrap/error message)))
             (def rootobj (fn [] (suss.core/root-obj)))))
