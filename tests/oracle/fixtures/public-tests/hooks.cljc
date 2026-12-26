(ns sample.hooks
  (:require [clojure.test :as t :refer [is deftest] :rename {is check}]))

(def events (atom []))
(defmethod t/report :begin-test-var [event]
  (swap! events conj (:name (meta (:var event)))))
(defmethod t/report :pass [event]
  (t/inc-report-counter :pass)
  (swap! events conj (:message event)))

(deftest selected (check (= 3 (+ 1 2)) :called))
(deftest unselected (check false "must not run"))
(defn test-ns-hook [] (selected))

(let [summary (t/run-tests)
      selected-only (t/run-test selected)]
  (prn :events @events)
  (prn :results (mapv (fn [s] (mapv s [:test :pass :fail :error])) [summary selected-only]))
  (when-not (every? t/successful? [summary selected-only])
    (throw (ex-info "Tests failed" summary))))
