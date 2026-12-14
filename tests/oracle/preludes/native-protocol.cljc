;; Native extension targets have different platform spellings.
(defprotocol NativeProbe (probe-value [x]))
(extend-type nil NativeProbe (probe-value [x] :nil))
(extend-type #?(:clj Number :suss number) NativeProbe (probe-value [x] :number))
(extend-type #?(:clj Boolean :suss boolean) NativeProbe (probe-value [x] :boolean))
(extend-type #?(:clj String :suss string) NativeProbe (probe-value [x] :string))
(extend-type #?(:clj clojure.lang.AFunction :suss function) NativeProbe (probe-value [x] :function))
(deftype DirectProbe [] NativeProbe (probe-value [this] :direct))
