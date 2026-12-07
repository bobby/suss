;; Suss-only helpers over the identity counter and the core error constructor.
#?(:suss (do (def uid (fn [x] (suss.bootstrap/identity-uid x)))
             (def error (fn [message] (suss.bootstrap/error message)))))
