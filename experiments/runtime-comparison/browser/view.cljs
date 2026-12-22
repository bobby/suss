(ns view)
(defn services [names] ((aget js/window "relayServices") names))
(defn bar [i ms maximum failed] ((aget js/window "relayBar") i ms maximum failed))
(defn row [i time service path code ms selected]
  ((aget js/window "relayRow") i time service path code ms selected))
