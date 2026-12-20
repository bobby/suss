;; The driver supplies the namespace and a nanosecond clock on each host.
(def events (mapv (fn [i] (mod (* 17 i) 64)) (range 1024)))

(defn histogram [xs]
  (let [counts (reduce (fn [m x] (assoc m x (inc (get m x 0)))) {} xs)]
    (reduce (fn [sum k] (+ sum (* (inc (* k k)) (get counts k)))) 0 (range 64))))

(defn pipeline [xs]
  (transduce (comp (map inc) (filter even?)) + 0 xs))

(defn build-vector [xs]
  (reduce + (into [] (map inc) xs)))

(defn render [xs]
  (count (apply str (map (fn [x] (str x ",")) xs))))

(defn batch [work n]
  (loop [i 0 total 0]
    (if (< i n)
      (recur (inc i) (+ total (work events)))
      total)))

(defn measure [work n rounds]
  (loop [i 0 out ""]
    (if (< i rounds)
      (let [start (now)
            result (batch work n)
            elapsed (- (now) start)]
        (recur (inc i) (str out elapsed "," result ";")))
      out)))

(defn suite [n rounds]
  (str (measure histogram n rounds)
       (measure pipeline n rounds)
       (measure build-vector n rounds)
       (measure render n rounds)))
