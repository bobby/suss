(def date-ms (fn [ms] #?(:clj (java.util.Date. (long ms)) :suss (suss.core/date-from-ms ms))))
