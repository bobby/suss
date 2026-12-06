;; Protocols for the reify corpus (#597). Suss has no Java interfaces, so
;; counted reifies ClojureScript's ICounted where Clojure reifies Counted.
(defprotocol Valued
  (value [this]))

(defprotocol Summing
  (sum [this n acc]))

(defn counted [n]
  (reify
    #?(:clj clojure.lang.Counted :default ICounted)
    (#?(:clj count :default -count) [_] n)))
