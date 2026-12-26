(ns sample.fail
  (:require [clojure.test :as t] [sample.passing] [sample.failing :as failing]))

(let [summary (t/run-tests 'sample.passing 'sample.failing)]
  (prn :totals (mapv summary [:test :pass :fail :error]))
  (prn :cleanup @failing/trace)
  (when-not (t/successful? summary)
    (throw (ex-info "Tests failed" summary))))
