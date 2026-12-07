;; Suss characters are one-unit strings (design doc section 4); char-str makes
;; a JVM char a string so a case can compare them.
(defn char-str [x] #?(:clj (if (char? x) (str x) x) :suss x))
