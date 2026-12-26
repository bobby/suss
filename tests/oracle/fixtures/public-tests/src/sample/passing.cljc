(ns sample.passing
  (:require [clojure.test :as t :refer [deftest is testing are use-fixtures]]))

(def trace (atom []))
(defn around [enter leave]
  (fn [f]
    (swap! trace conj enter)
    (try (f) (finally (swap! trace conj leave)))))

(use-fixtures :once (around :open :close))
(use-fixtures :each (around :outer :outer-end) (around :inner :inner-end))

(deftest arithmetic
  (testing "values"
    (testing "squares"
      (is (= ["squares" "values"] (vec t/*testing-contexts*)))
      (are [n square] (= (* n n) square) 2 4 3 9))
    (is (= 1 (do (swap! trace conj :body) 1))
        (do (swap! trace conj :message) "exactly once"))
    (is (thrown? clojure.lang.ExceptionInfo (throw (ex-info "oops" {}))))
    (is (thrown-with-msg? clojure.lang.ExceptionInfo #"oops" (throw (ex-info "oops!" {}))))))
