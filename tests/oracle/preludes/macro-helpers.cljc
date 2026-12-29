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

;; `defmulti` and `defonce` define what was only declared.
(declare area-by late)
(defmulti area-by identity)
(defmethod area-by :square [_] 4)
(defonce late 7)
(defmacro read-declared [] [(area-by :square) late])

;; `defmulti` replaces a value that is no multimethod.
(def replaced-value 5)
(defmulti replaced-value identity)
(defmethod replaced-value :default [_] :default-method)
(defmacro read-replaced [] (replaced-value 1))

;; A plain function reads the hierarchy too.
(derive ::cat ::animal)
(defn kind-in-hierarchy [k] (cond (isa? k ::animal) :animal :else :unknown))
(defmacro hierarchy-kind [k] (kind-in-hierarchy k))
(def early-kind (hierarchy-kind ::dog))
(derive ::dog ::animal)

;; Methods that a function at the top level adds.
(defmulti looped identity)
(run! (fn [k] (defmethod looped k [_] [:looped k])) [:a :b])
(defmacro read-looped [k] (looped k))

;; A definition replaces a referred name after a macro used that.
(defn last-of [x] (last x))
(def last-before (last [1 2 3]))
(defmacro read-last-before [] [(last-of [4 5]) last-before])
(def shown-last-before (read-last-before))
(defn last [x] [:own x])
(defmacro read-last [] [(last 1) (last-of [4 5]) last-before])

;; A multimethod defined anew, without its earlier methods.
(defmulti renewed :shape)
(defmethod renewed :square [_] :old)
(defmacro read-renewed [k] (renewed k))
(def renewed-before (read-renewed {:shape :square}))
(def renewed nil)
(defmulti renewed :form)
(defmethod renewed :round [_] :new)
(defmethod renewed :default [_] :none)

;; A macro that expands to a method inside a `let`.
(defmulti routed identity)
(defmacro defroute [k v] `(let [v# ~v] (defmethod routed ~k [_#] v#)))
(defroute :a 1)
(defmacro read-routed [k] (routed k))

;; A function older than the newest value, and a parameter of its name.
(def registered (atom {}))
(defn view-registered [] @registered)
(defn count-registered [registered] (count registered))
(def registered (atom {:v 2}))
(defmacro register [k] (swap! registered assoc k 1) k)
(def registered-name (register :a))
(defmacro read-registered [] [(view-registered) (count-registered {:b 1})])
