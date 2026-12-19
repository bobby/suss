;; Macros that read their own call form's metadata.
(defmacro form-tag [] (get (meta &form) :probe))
(defmacro form-line [] (get (meta &form) :line))
(defmacro preserve-argument [x] x)
(defmacro switch-arguments [a b] [b a])
