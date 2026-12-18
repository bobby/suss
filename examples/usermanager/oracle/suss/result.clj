;; JVM-only subset of the generated Result API used by the shared app.
(ns suss.result)
(deftype Ok [args])
(deftype Err [args])
(defn ok ([] (Ok. [])) ([x] (Ok. [x])))
(defn err [x] (Err. [x]))
(defn ok? [r] (instance? Ok r))
(defn err? [r] (instance? Err r))
(defn value [r] (first (if (ok? r) (.-args ^Ok r) (.-args ^Err r))))
(defn unwrap! [r]
  (if (ok? r) (value r)
      (throw (ex-info "Unwrapped Err" {:type :suss.result/error :error (value r) :result r}))))
