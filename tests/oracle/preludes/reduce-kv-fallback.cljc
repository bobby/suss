;; A map type without its own kv-reduce, so reduce-kv falls back to reducing
;; its entries. Entries are real map entries, not entry-shaped vectors.
(def entry (fn [k v] (first {k v})))
#?(:clj
   (deftype KvReduceFallback [entries]
     clojure.lang.IPersistentMap
     (assoc [_ k v]
       (KvReduceFallback. (conj (vec (remove #(= k (key %)) entries)) (entry k v))))
     (assocEx [this k v] (throw (ex-info "unsupported" {})))
     (without [_ k] (KvReduceFallback. (vec (remove #(= k (key %)) entries))))
     (containsKey [_ k] (boolean (some #(= k (key %)) entries)))
     (entryAt [_ k] (some #(when (= k (key %)) %) entries))
     (valAt [this k] (some-> (.entryAt this k) val))
     (valAt [this k not-found] (if-let [e (.entryAt this k)] (val e) not-found))
     (count [_] (count entries))
     (cons [this o] (.assoc this (key o) (val o)))
     (empty [_] (KvReduceFallback. []))
     (equiv [this other] (identical? this other))
     (seq [_] (seq entries))
     (iterator [_] (.iterator ^Iterable (or (seq entries) ()))))
   :default
   (deftype KvReduceFallback [entries]
     IAssociative
     (-contains-key? [_ k] (boolean (some #(= k (key %)) entries)))
     (-assoc [_ k v]
       (KvReduceFallback. (conj (vec (remove #(= k (key %)) entries)) (entry k v))))
     ISeqable
     (-seq [_] (seq entries))))

(def kv-fallback-sample (KvReduceFallback. [(entry :a 1) (entry :b 2) (entry :c 3)]))
