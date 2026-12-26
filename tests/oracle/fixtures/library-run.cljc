;; The caller requires clojure.test as t and passes the selected namespace.
;; Count reports independently for each Var and verify the namespace total.
(defn observe-library [target]
  (let [events (atom [0 0 0])
        original t/report
        report (fn [event]
                 (case (:type event)
                   :begin-test-var (reset! events [0 0 0])
                   :pass (swap! events update 0 inc)
                   :fail (swap! events update 1 inc)
                   :error (swap! events update 2 inc)
                   :end-test-var
                   (let [[p f e] @events]
                     (println "VAR" (name (:name (meta (:var event)))) p f e))
                   nil)
                 (original event))
        summary (binding [t/report report] (t/run-tests target))]
    (println "TOTAL" target (:test summary) (:pass summary) (:fail summary) (:error summary))
    (when (or (zero? (:test summary)) (not (t/successful? summary)))
      (throw (ex-info "Incomplete or failing library tests" summary)))))
