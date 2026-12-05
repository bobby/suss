;; Subvectors of a 65-item vector, across the 32-item tail boundary.
(def sv-base (with-meta [0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64] {:origin 7}))
(def sv-view (with-meta (subvec sv-base 31 64) {:marker 17}))
(def sv-parent (subvec sv-base 29 65))
(def sv-nested (subvec sv-parent 2 5))
;; Records evaluation order as digits.
(def sv-effects (atom 0))
(def sv-mark (fn [digit value] (swap! sv-effects #(+ (* % 10) digit)) value))
