;; Suss-only helpers over the identity counter, the core error constructor and
;; the root object, which the default IHash adapter hashes to 0.
#?(:suss (do (def uid (fn [x] (suss.bootstrap/identity-uid x)))
             (def error (fn [message] (suss.bootstrap/error message)))
             (def rootobj (fn [] (suss.core/root-obj)))))
