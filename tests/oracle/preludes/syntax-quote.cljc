(defmacro add-one [x] `(+ ~x 1))

(defmacro sum-inputs [& xs] `(+ ~@xs))

(defmacro define-adder [name n] `(defn ~name [x#] (+ x# ~n)))

(defmacro reading [text & body] `(with-in-str ~text ~@body))

(defmacro twice [x] `(let [value# ~x] (+ value# value#)))

(defmacro quoted-data [x] `(quote {:a [~x] :b #{~x}}))

(defmacro quoted-vector [x xs] `(quote [~x ~@xs]))
