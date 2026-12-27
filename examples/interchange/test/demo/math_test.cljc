(ns demo.math-test
  (:require [clojure.test :refer [deftest is]]
            [demo.math :as math]))

(deftest shared
  (is (= 41 (math/green 41)))
  (is (= 42 (math/step (math/green 41))))
  (is (= 0 (math/step 4294967295))))
