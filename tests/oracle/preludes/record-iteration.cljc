;; record-iter builds the iterator a record returns, over lookup m with declared
;; fields and an extension iterator: Suss's RecordIter or JVM Clojure's
;; clojure.lang.RecordIterator. The stand-in extensions and lookup record the
;; calls they see in trace, an atom.
#?(:clj (import '[clojure.lang RecordIterator]))
#?(:suss
   (do
     (deftype EmptyRecordExtension [] Object
       (hasNext [_] false)
       (next [_] :empty-extension)
       (remove [_] nil))
     (deftype TracedRecordExtension [trace] Object
       (hasNext [_] (swap! trace conj :has-next) true)
       (next [_] (swap! trace conj :next) :extension-result)
       (remove [_] nil))
     (deftype ThrowingRecordLookup [trace] ILookup
       (-lookup [_ k] (swap! trace conj k) (if (= k :a) (throw (ex-info "lookup-failure" {})) 19))
       (-lookup [_ k not-found] (swap! trace conj k) (if (= k :a) (throw (ex-info "lookup-failure" {})) 19)))))

(def record-iter (fn [m fields ext]
  #?(:clj (RecordIterator. m fields ext)
     :suss (RecordIter. 0 m (count fields) fields ext))))

(def empty-ext (fn []
  #?(:clj (reify java.util.Iterator (hasNext [_] false) (next [_] :empty-extension))
     :suss (EmptyRecordExtension.))))

(def traced-ext (fn [trace]
  #?(:clj (reify java.util.Iterator
            (hasNext [_] (swap! trace conj :has-next) true)
            (next [_] (swap! trace conj :next) :extension-result))
     :suss (TracedRecordExtension. trace))))

(def throwing-lookup (fn [trace]
  #?(:clj (reify clojure.lang.ILookup
            (valAt [_ k] (swap! trace conj k) (if (= k :a) (throw (ex-info "lookup-failure" {})) 19))
            (valAt [_ k not-found] (swap! trace conj k) (if (= k :a) (throw (ex-info "lookup-failure" {})) 19)))
     :suss (ThrowingRecordLookup. trace))))
