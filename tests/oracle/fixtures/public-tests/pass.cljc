(ns sample.pass
  (:require [clojure.test :as t] [sample.passing :as passing] [sample.failing]))

(let [first-run (t/run-tests 'sample.passing)
      second-run (t/run-all-tests #"sample\.passing")
      one (t/run-test-var #'passing/arithmetic)]
  (prn :passing (mapv (fn [s] (mapv s [:test :pass :fail :error])) [first-run second-run one]))
  (prn :trace @passing/trace)
  (when-not (every? t/successful? [first-run second-run one])
    (throw (ex-info "Tests failed" first-run))))
