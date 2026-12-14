;; The Suss array constructor creates an object array initialized in order.
#?(:clj (defn array [& items] (object-array items)))
