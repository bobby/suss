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

;; A definition keeps the values that names had where it stands.
(def options {:a 1})

(def option-names (vec (keys options)))

(def options (assoc options :b 2))

(defmacro read-options [] options)

(defmacro read-option-names [] option-names)

(def start 1)

(def finish (inc start))

(def start 10)

(defmacro span [] [start finish])

(defn wrap [x] [:original x])

(def wrap (let [original wrap] (fn [x] [:wrapped (original x)])))

(defmacro wrapped [x] (wrap x))

(defonce once-only 1)

(defonce once-only 2)

(defmacro read-once [] once-only)

(defn replaced-template [x] `(peek ~x))

(defmacro peeked-later [x] (replaced-template x))

(defn first-of [x] (first x))

(defmacro read-first [x] (first-of x))

(defprotocol Width (width [this]))

(defrecord Column [size] Width (width [_] size))

(defmacro column-width [size] (width (->Column size)))

(defmulti size-of identity)

(defmethod size-of :small [_] 1)

(defmacro measured [size] (size-of size))

(doseq [[size value] {:medium 2 :large 3}] (defmethod size-of size [_] value))

(defmacro define-size [size value] `(defmethod size-of ~size [_#] ~value))

(define-size :huge 4)

(derive ::square ::shape)

(defmulti sides identity)

(defmethod sides ::shape [_] :some)

(defmacro sides-of [shape] (sides shape))

(derive ::circle ::shape)

(defmacro define-all [& forms] `(do ~@forms))

(define-all (def one 1) (def two (inc one)))

(defmacro counted [] [one two])

(def ^{:doc "Replaced."} documented "Kept." 4)

(defmacro read-documented [] documented)
