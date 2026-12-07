;; unbound? is true of the value of a declared var with no root binding.
(def unbound? (fn [x] (instance? #?(:clj clojure.lang.Var$Unbound :suss suss.core/VarUnbound) x)))
