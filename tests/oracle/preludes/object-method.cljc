;; JVM deftype requires a declared interface for custom methods.
#?(:clj (definterface ProbeMethods (score [n]) (self []) (capture []) (readValue [])))
(deftype ObjectProbe [value]
  #?(:clj ProbeMethods :suss Object)
  (score [this delta] (+ value delta))
  (self [this] this)
  (capture [this] (fn [] value))
  (readValue [this] value))
(def object-probe (ObjectProbe. 7))
