;; Reduces 0..34 and stops at `stop` with `terminal`, across the 32-item
;; chunk boundary. Mode 0 is reduce with an init, 1 without, 2 reduce-kv.
;; The step checks it sees each item once, in order, with the running sum.
(def reduction-boundary-next (atom 0))
(def reduction-boundary-count (atom 0))
(def reduction-boundary-sum (atom 0))
(def reduction-boundary-step
  (fn [stop terminal acc x]
    (when (> x stop) (throw (ex-info "past stop" {:x x})))
    (when-not (== x @reduction-boundary-next) (throw (ex-info "out of order" {:x x})))
    (when-not (== acc (/ (* x (dec x)) 2)) (throw (ex-info "wrong sum" {:x x})))
    (swap! reduction-boundary-next inc)
    (swap! reduction-boundary-count inc)
    (swap! reduction-boundary-sum + x)
    (if (== x stop) (reduced terminal) (+ acc x))))
(def reduction-boundary-probe
  (fn [mode stop terminal]
    (reset! reduction-boundary-next (if (== mode 1) 1 0))
    (reset! reduction-boundary-count 0)
    (reset! reduction-boundary-sum 0)
    (let [v (loop [v [] i 0] (if (< i 35) (recur (conj v i) (inc i)) v))
          result
          (cond
            (== mode 2) (reduce-kv
                         (fn [acc k x]
                           (when-not (== k x) (throw (ex-info "wrong key" {:k k})))
                           (reduction-boundary-step stop terminal acc x))
                         0 v)
            (== mode 1) (reduce (fn [acc x] (reduction-boundary-step stop terminal acc x)) v)
            :else (reduce (fn [acc x] (reduction-boundary-step stop terminal acc x)) 0 v))]
      [result @reduction-boundary-count @reduction-boundary-next @reduction-boundary-sum])))
