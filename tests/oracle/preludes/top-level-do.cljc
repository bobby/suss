;; Each form of a top-level `do`, and of what a top-level macro call expands
;; to, is evaluated before the next is compiled (#960).

;; A macro is there for the forms after it, also in a nested `do`.
(do (defmacro one [] 1) (def one-value (one)))
(do (def base 1) (do (defmacro above [] `(inc base)) (do (def above-value (above)))))

;; It can use what the same `do` defined, with the value of that time.
(do (defn twice [x] (* 2 x)) (defmacro doubled [x] (twice x)) (def doubled-value (doubled 21)))
(do (def n 1) (defmacro read-n [] n) (def first-n (read-n)) (def n 10) (def second-n (read-n)))
(do (defmulti area :shape)
    (defmethod area :square [_] :four)
    (defmacro read-area [m] (area m))
    (def square-area (read-area {:shape :square}))
    (defmethod area :round [_] :pi)
    (def round-area (read-area {:shape :round})))

;; Macros that expand to a macro, alone and with forms that use it.
(defmacro defconstant [name value] `(defmacro ~name [] ~value))
(defconstant five 5)
(defmacro defconstant-and-value [name value]
  `(do (defmacro ~name [] ~value) (def ~(symbol (str name "-value")) (~name))))
(defconstant-and-value six 6)
(defmacro defconstants [& pairs]
  `(do ~@(map (fn [[name value]] `(defconstant ~name ~value)) (partition 2 pairs))))
(defconstants seven 7 eight 8)
(defmacro with-helper []
  `(do (defn ~'helper [x#] [:helped x#])
       (defmacro ~'use-helper [x#] (~'helper x#))
       (def ~'helped (~'use-helper 3))))
(with-helper)
(defmacro read-helper [x] (helper x))

;; Macros called in an expansion see what it defined, also without a new macro.
(def level 1)
(defmacro read-level [] level)
(def level-first (read-level))
(declare late)
(defmacro call-late [] (late))
(defmacro raise-level []
  `(do (def ~'level 2) (def ~'level-second (read-level)) (defn ~'late [] :late) (def ~'late-value (call-late))))
(raise-level)

;; A value next to a multimethod is updated, and methods are kept.
(defmacro value-and-multi [value] `(do (def ~'beside ~value) (defmulti ~'sides :shape)))
(value-and-multi 1)
(defmacro read-beside [] beside)
(def beside-first (read-beside))
(value-and-multi 2)
(defmacro defsides [shape n] `(defmethod sides ~shape [_#] ~n))
(defmacro sides-around-a-macro []
  `(do (def ~'other 1) (defsides :triangle 3) (defmacro ~'between [] 1) (defsides :square 4)))
(sides-around-a-macro)
(defmacro count-sides [shape] (sides {:shape shape}))

;; A macro that defines a name and registers it.
(def registry (atom []))
(defmacro defregistered [name value]
  `(do (def ~name ~value) (swap! registry conj '~name) (def ~(symbol (str name "-count")) (count @registry))))
(defregistered alpha 1)
(defmacro read-alpha [] [alpha @registry])
(def alpha-first (read-alpha))
(defregistered beta 2)
(defmacro read-beta [] [alpha beta beta-count @registry])

;; The same with a method, and in a `do`.
(def kinds (atom []))
(defmulti sized :kind)
(defmacro defsized [kind n] `(do (defmethod sized ~kind [_#] ~n) (swap! kinds conj ~kind)))
(defsized :small 1)
(defsized :large 2)
(defmacro read-sized [kind] [(sized {:kind kind}) @kinds])
(def sized-first (read-sized :small))
(do (def plain 1) (swap! kinds conj :do) (defsized :huge 3) (swap! kinds conj :end))
(defmacro read-plain [] [plain @kinds])

;; A local name is not the macro.
(do (defmacro shadowed [] :macro) (def shadowed-value [(shadowed) (let [shadowed (fn [] :local)] (shadowed))]))

;; A macro replaces one of the same name, also for the forms after it.
(do (defmacro changed [] 1) (def changed-first (changed)) (defmacro changed [] 2) (def changed-second (changed)))

;; Imports and namespaces.
(ns top.second)
(ns user)
(do (require '[clojure.string :as string]) (def upper (string/upper-case "a")))
(defmacro require-as [library alias] `(require '[~library :as ~alias]))
(require-as clojure.set sets)
(def united (sets/union #{1} #{2}))
(do (ns top.first (:require [clojure.string :as text]))
    (defn own [s] (text/reverse s))
    (defmacro reversed [s] (own s))
    (def here [(reversed "abc") (str *ns*)]))
(do (def there (str *ns*))
    (in-ns 'top.second)
    (def here (str *ns*))
    (defmacro where [] (str *ns*)))
(defmacro in-namespace [name & body] `(do (ns ~name) ~@body))
(in-namespace top.third (defn five [] 5) (defmacro call-five [] (five)) (def called (call-five)))
(ns user)
