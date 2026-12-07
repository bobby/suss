;; A private var in another namespace, for the qualified-call case.
(ns apply.private)
(def ^:private hidden (fn [x] (+ x 1)))
(ns user)
