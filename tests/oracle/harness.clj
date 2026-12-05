;; Evaluate oracle cases on JVM Clojure for scripts/oracle.py.
;; Arguments: a prelude file ("" for none), an EDN file of [id source]
;; pairs, and the output file. Each output line is id, V (value) or
;; E (error), and the pr-str text with every character outside printable
;; ASCII written as \uXXXX, tab-separated.
(ns oracle.harness
  (:require [clojure.edn :as edn]
            [clojure.walk :as walk]))

(def timeout-ms 10000)

(defn jvm-form
  "ClojureScript's (catch :default e ...) catches everything, as Throwable does."
  [form]
  (walk/prewalk
   (fn [x]
     (if (and (seq? x) (= 'catch (first x)) (= :default (second x)))
       (list* 'catch 'Throwable (nnext x))
       x))
   form))

(defn escape [s]
  (apply str (map (fn [c]
                    (let [i (int c)]
                      (if (or (< i 32) (> i 126) (= c \\) (= c \"))
                        (format "\\u%04x" i)
                        (str c))))
                  s)))

(defn evaluate [source]
  (binding [*ns* (the-ns 'user)
            *out* (java.io.StringWriter.)
            *err* (java.io.StringWriter.)
            *print-namespace-maps* false
            *print-length* nil
            *print-level* nil
            *print-meta* false
            *print-dup* false
            *print-readably* true]
    (let [form (read-string {:read-cond :allow :features #{:clj}} (str "(do " source "\n)"))]
      (pr-str (eval (jvm-form form))))))

(defn outcome [source]
  (let [result (future (try ["V" (evaluate source)]
                            (catch Throwable t
                              ;; A compiler error wraps the error the case raised.
                              (let [t (loop [t t]
                                        (if (and (instance? clojure.lang.Compiler$CompilerException t) (ex-cause t))
                                          (recur (ex-cause t))
                                          t))]
                                ["E" (str (.getName (class t)) ": " (ex-message t))]))))]
    (deref result timeout-ms ["E" (str "timed out after " timeout-ms " ms")])))

(defn load-prelude
  "Like load-file, but takes the :clj branch of reader conditionals in any
  file and rewrites (catch :default ...) as the cases do."
  [path]
  (binding [*ns* (the-ns 'user)
            *file* path]
    (let [reader (clojure.lang.LineNumberingPushbackReader.
                  (java.io.StringReader. (slurp path :encoding "UTF-8")))]
      (loop []
        (let [form (read {:read-cond :allow :features #{:clj} :eof ::eof} reader)]
          (when-not (= ::eof form)
            (eval (jvm-form form))
            (recur)))))))

(let [[prelude cases-path out-path] *command-line-args*]
  (when (seq prelude)
    (load-prelude prelude))
  (with-open [out (clojure.java.io/writer out-path :encoding "UTF-8")]
    (doseq [[id source] (edn/read-string (slurp cases-path :encoding "UTF-8"))]
      (let [[kind text] (outcome source)]
        (.write out (str id "\t" kind "\t" (escape text) "\n")))))
  (shutdown-agents)
  (System/exit 0))
