(defmacro add-one [x] `(+ ~x 1))

(defmacro sum-inputs [& xs] `(+ ~@xs))

(defmacro twice [x] `(let [value# ~x] (+ value# value#)))

(defmacro quoted-data [x] `(quote {:a [~x] :b #{~x}}))

(defmacro quoted-vector [x xs] `(quote [~x ~@xs]))

