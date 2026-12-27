(ns sample.hooks
  (:require [clojure.test :as t :refer :all :rename {is check run-tests suite}]))

(def events (atom []))
(defmethod t/report :begin-test-var [event]
  (swap! events conj (:name (meta (:var event)))))
(defmethod t/report :pass [event]
  (t/inc-report-counter :pass)
  (t/inc-report-counter :custom)
  (swap! events conj (:message event)))

(deftest selected (check (= 3 (+ 1 2)) :called))
(deftest unselected (check false "must not run"))
(defn test-ns-hook [] (selected))

(defn helper [] :ordinary)
(prn :non-test (t/run-test helper))
(let [seen (atom [])]
  (binding [t/report (fn [event] (swap! seen conj (:type event)))]
    (suite))
  (prn :reported @seen))
(reset! events [])
(let [summary (suite)
      selected-only (t/run-test selected)]
  (prn :events @events)
  (prn :custom (:custom summary) (:custom selected-only))
  (prn :results (mapv (fn [s] (mapv s [:test :pass :fail :error])) [summary selected-only]))
  (when-not (every? t/successful? [summary selected-only])
    (throw (ex-info "Tests failed" summary))))
