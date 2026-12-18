;; JVM-only counterparts of the declarations in api.wit used by the shared app.
(ns suss.wit)
(defrecord Failure [kind message])
(defrecord Department [id name])
(defrecord User [id first-name last-name email department-id])
(defrecord Patch [first-name last-name email department-id])
(defrecord Form [id first-name last-name email department-id])
(defrecord JoinedUser [value department-name])
(defrecord View [kind users user departments changes location message])

(deftype Present [payload])
(defn present [x] (Present. x))
(defn value [^Present x] (.-payload x))
