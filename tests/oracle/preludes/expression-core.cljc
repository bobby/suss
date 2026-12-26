(ns user (:require [clojure.edn] [clojure.string :as string] [clojure.set :as sets]
                   [clojure.walk :as walk] [clojure.zip :as zip]
                   [clojure.pprint :as pp] [clojure.data :as data] [clojure.math :as math]))
(def ^:dynamic *portable-binding* :unset)
(defrecord WalkRecord [value])
(def portable-root 10)
