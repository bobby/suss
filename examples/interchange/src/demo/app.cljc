(ns demo.app
  (:require [demo.math :as math]
            #?(:suss [demo.host :as host])))

(defn run [x]
  (#?(:suss host/step :default math/step) (math/green x)))
