;; Counters and a trace the cases reset and read, held in atoms.
(def lazy-map-count (atom 0))
(def lazy-filter-count (atom 0))
(def lazy-transform-trace (atom []))
