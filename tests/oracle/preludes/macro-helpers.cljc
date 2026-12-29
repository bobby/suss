(def base 10)

(defn- shift [x] (+ base x))

(defmacro shifted [x] (shift x))

(defn double-shift [x] (* 2 (shift x)))

(defmacro shifted-twice [x] (double-shift x))

(defmacro through-var [x] (#'shift x))

(def table {:one 1 :two [1 2]})

(defmacro look-up [k] (get table k))

(defmulti kind (fn [x] (cond (number? x) :number (symbol? x) :symbol :else :other)))

(defmethod kind :number [_] :a-number)

(defmethod kind :default [_] :something)

(defmacro kind-of [x] (kind x))

(defmethod kind :symbol [_] :a-symbol)

(defrecord Field [label width])

(defprotocol Render (render [this]))

(extend-type Field Render (render [this] [(:label this) (:width this)]))

(defmacro field [label width] (render (->Field label width)))

(declare is-even?)

(defn is-odd? [n] (if (zero? n) false (is-even? (dec n))))

(defn is-even? [n] (if (zero? n) true (is-odd? (dec n))))

(defmacro parity [n] (if (is-even? n) :even :odd))

(defmacro squared [x] `(* ~x ~x))

(defn area [side] (squared side))

(defmacro area-of [side] (area side))

(defmacro inner [x] (shift x))

(defmacro outer [x] `(+ (inner ~x) ~(shift x)))

(defn expand-steps [value forms]
  (reduce (fn [acc form] (if (seq? form) (list* (first form) acc (rest form)) (list form acc))) value forms))

(defmacro thread [value & forms] (expand-steps value forms))

(def counter (atom 0))

(defn next-id [] (swap! counter inc))

(defmacro unique [] (next-id))

(def setting :first)

(defmacro read-setting [] setting)

(def before (read-setting))

(def setting :second)

(def after (read-setting))

(defn peek "Not core's." [x] [:mine x])

(defmacro peeked [x] (peek x))
