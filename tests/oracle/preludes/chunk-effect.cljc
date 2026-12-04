;; A hand-written chunked lazy producer that records each item it realizes,
;; to observe how much of a chunked seq first, nth, reduce and concat force.
;; It uses the public chunk API, not map or filter.
(def chunk-effect-trace (atom []))
(def chunk-effect-attempts (atom 0))
(def chunk-effect-fail (atom false))
(def chunk-reducer-trace (atom []))
(def chunk-effect-input
  (fn [n] (loop [v [] i 0] (if (< i n) (recur (conj v i) (inc i)) v))))
(def chunk-effect-record
  (fn [x]
    (swap! chunk-effect-trace conj x)
    (when (and @chunk-effect-fail (== x 32)) (throw (ex-info "chunk failed" {:x x})))
    x))
;; Suss's plain session expands no source macros (lazy-seq, when-let), so
;; the Suss branch builds the LazySeq itself.
;; On the JVM, lazy-seq's body clears its locals after its first run, so
;; a retry after a throw would fail; the constructor keeps f.
(def chunk-lazy #?(:clj (fn [f] (clojure.lang.LazySeq. f)) :default (fn [f] (new LazySeq nil f nil nil))))
(def chunk-effect-producer
  (fn chunk-effect-producer [input]
    (chunk-lazy
     (fn []
      (swap! chunk-effect-attempts inc)
      (let [s (seq input)]
        (when s
         (if (chunked-seq? s)
          (let [c (chunk-first s) n (count c) output (chunk-buffer n)]
            (loop [i 0]
              (when (< i n)
                (chunk-append output (chunk-effect-record (nth c i)))
                (recur (inc i))))
            (chunk-cons (chunk output) (chunk-effect-producer (chunk-rest s))))
          (cons (chunk-effect-record (first s)) (chunk-effect-producer (rest s))))))))))
(def chunk-effect-reset
  (fn []
    (reset! chunk-effect-trace [])
    (reset! chunk-effect-attempts 0)
    (reset! chunk-effect-fail false)
    (reset! chunk-reducer-trace [])))
(def chunk-effect-snapshot
  (fn [value] [value @chunk-effect-attempts @chunk-effect-trace]))
(def chunk-demand-observations
  (fn [n]
    (chunk-effect-reset)
    (let [pending (chunk-effect-producer (chunk-effect-input n))
          before (chunk-effect-snapshot -1)
          first-value (chunk-effect-snapshot (first pending))
          within (chunk-effect-snapshot (nth pending (if (< n 32) (dec n) 31)))
          crossing (chunk-effect-snapshot
                     (if (> n 32) (nth pending 32)
                       (if (next (loop [s (seq pending) i 0] (if (< i (dec n)) (recur (next s) (inc i)) s))) 99 -1)))
          next-value (chunk-effect-snapshot (if (> n 33) (nth pending 33) -1))
          last-value (chunk-effect-snapshot (nth pending (dec n)))
          repeated (chunk-effect-snapshot (first pending))]
      [before first-value within crossing next-value last-value repeated])))
(def chunk-retry-observations
  (fn []
    (chunk-effect-reset)
    (reset! chunk-effect-fail true)
    (let [pending (chunk-effect-producer (chunk-effect-input 65))
          decorated (with-meta pending {:marker 17})
          before (chunk-effect-snapshot (get (meta decorated) :marker))
          first-value (chunk-effect-snapshot (first decorated))
          caught (chunk-effect-snapshot (try (nth decorated 32) (catch :default e (ex-message e))))
          status [(realized? pending) (realized? (chunk-rest (seq pending)))]]
      (reset! chunk-effect-fail false)
      (let [retried (chunk-effect-snapshot (nth decorated 32))
            same-chunk (chunk-effect-snapshot (nth pending 33))
            last-value (chunk-effect-snapshot (nth pending 64))
            repeated (chunk-effect-snapshot (first decorated))]
        [before first-value caught status retried same-chunk last-value repeated]))))
(def chunk-reduced-observations
  (fn [stop]
    (chunk-effect-reset)
    (let [pending (chunk-effect-producer (chunk-effect-input 65))
          result (reduce (fn [acc x]
                           (swap! chunk-reducer-trace conj x)
                           (if (== x stop) (reduced x) x)) -1 pending)]
      [result @chunk-effect-attempts @chunk-effect-trace @chunk-reducer-trace])))
(def chunk-concat-observations
  (fn []
    (chunk-effect-reset)
    (let [pending (chunk-effect-producer (chunk-effect-input 65))
          joined (concat (list -1) pending)
          before (chunk-effect-snapshot -1)
          prefix (chunk-effect-snapshot (first joined))
          first-value (chunk-effect-snapshot (nth joined 1))
          within (chunk-effect-snapshot (nth joined 32))
          crossing (chunk-effect-snapshot (nth joined 33))
          repeated (chunk-effect-snapshot (nth joined 1))]
      [before prefix first-value within crossing repeated])))
