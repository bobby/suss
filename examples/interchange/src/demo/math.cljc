(ns demo.math
  (:require [lambdaisland.ansi :as ansi]))

(defn green [x]
  (nth (ansi/color-24-bit [0 x 0]) 2))

(defn step [x]
  (if (= x 4294967295) 0 (inc x)))
