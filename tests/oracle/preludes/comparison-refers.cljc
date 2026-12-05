;; Alias comparison-provider as p and refer its comparison functions,
;; which then replace clojure.core's in user (#597).
(ns user
  (:require [comparison-provider :as p :refer [< <= > >= ==]]))
