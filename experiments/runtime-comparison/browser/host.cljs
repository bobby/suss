(ns host)
(defn element [key] (.getElementById js/document key))
(defn set-text [key text] (set! (.-textContent (element key)) text))
(defn value [key] (.-value (element key)))
