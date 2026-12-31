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
