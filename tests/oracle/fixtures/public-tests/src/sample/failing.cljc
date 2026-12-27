(ns sample.failing
  (:require [clojure.test :refer :all]))

(def trace (atom []))
(use-fixtures :each
  (fn [f] (try (f) (finally (swap! trace conj :cleanup)))))

(deftest- broken
  (testing "nested"
    (testing "diagnostic"
      (is (= 1 2) "intentional failure")))
  (is (thrown? clojure.lang.ExceptionInfo :no-throw))
  (is (thrown-with-msg? clojure.lang.ExceptionInfo #"missing" (throw (ex-info "oops" {}))))
  (is (throw (ex-info "inside" {})))
  (throw (ex-info "outside" {})))
