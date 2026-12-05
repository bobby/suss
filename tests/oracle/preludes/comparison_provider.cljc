;; A namespace defining its own comparison functions, for the
;; comparison-refers corpus (#597).
(ns comparison-provider
  (:refer-clojure :exclude [< <= > >= ==]))
(def < (fn [x y] 77))
(def <= (fn [x y] 78))
(def > (fn [x y] 79))
(def >= (fn [x y] 80))
(def == (fn [x y] 81))
