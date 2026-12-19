"""Enumerated whole-form adaptations for complete sorted collections authoring."""
import re
from cljs_inventory import Scanner

def lower_definition(source, name):
    """Mechanical pinned defn expansion for this closed whole-source group.

    Preserve the original body bytes and all signatures. Reject declaration
    shapes outside the audited group rather than dropping metadata or branches.
    This runs only in the development importer, never in shipped evaluation.
    """
    forms = Scanner(source).all()
    if len(forms) != 1 or forms[0].kind != 'list':
        raise ValueError('expected complete declaration')
    top = forms[0]
    children = top.children
    if children[0].text not in ('defn', 'defn-'):
        return source
    if len(children) < 3:
        raise ValueError('missing function declaration')
    if children[1].kind != 'atom' or children[1].text != name:
        raise ValueError('definition identity or metadata outside audited group')
    i = 2
    attributes = []
    if children[i].kind == 'string':
        attributes.append(':doc ' + source[children[i].start:children[i].end])
        i += 1
    signatures = children[i:]
    if not signatures:
        raise ValueError('missing function signatures')
    if signatures[0].kind == 'vector':
        arglists = [source[signatures[0].start:signatures[0].end]]
    else:
        if any(s.kind != 'list' or not s.children or s.children[0].kind != 'vector'
               for s in signatures):
            raise ValueError('function attributes or signatures outside audited group')
        arglists = [source[s.children[0].start:s.children[0].end] for s in signatures]
    attributes.append(":arglists '(" + ' '.join(arglists) + ')')
    if children[0].text == 'defn-':
        attributes.append(':private true')
    body = source[signatures[0].start:top.end - 1]
    return '(def ^{' + ' '.join(attributes) + '} ' + name + '\n  (fn ' + body + '))'
NAMES = ['StringIter', 'string-iter', 'ArrayIter', 'array-iter', 'INIT', 'START',
         'SeqIter', 'seq-iter', 'nil-iter', 'iter',
         'ES6Iterator', 'es6-iterator', 'ES6EntriesIterator', 'es6-entries-iterator',
         'ES6SetEntriesIterator', 'es6-set-entries-iterator',
         'tree-map-seq-push', 'PersistentTreeMapSeq', 'create-tree-map-seq',
         'tree-map-add', 'tree-map-append', 'tree-map-remove', 'tree-map-replace',
         'ValSeq', 'vals', 'PersistentTreeMap', 'PersistentTreeSet',
         'sorted-map', 'sorted-map-by', 'sorted-set', 'sorted-set-by',
         'take-while', 'mk-bound-fn', 'subseq', 'rsubseq']
CLASSES = ['StringIter', 'ArrayIter', 'SeqIter', 'ES6Iterator',
           'ES6EntriesIterator', 'ES6SetEntriesIterator', 'PersistentTreeMapSeq',
           'ValSeq', 'PersistentTreeMap', 'PersistentTreeSet']
DOSEQ = '''(loop [sorted-seq__ (seq coll) sorted-chunk__ nil sorted-count__ 0 sorted-i__ 0]
      (if (cljs.core/< sorted-i__ sorted-count__)
        (let [sorted-entry__ (suss.bootstrap/direct-protocol-call IIndexed -nth sorted-chunk__ sorted-i__)
              k (nth sorted-entry__ 0 nil) v (nth sorted-entry__ 1 nil)]
          (f v k)
          (recur sorted-seq__ sorted-chunk__ sorted-count__ (cljs.core/inc sorted-i__)))
        (let [__suss_m4_doseq_when_let_0 (seq sorted-seq__)]
          (when __suss_m4_doseq_when_let_0
            (let [sorted-seq__ __suss_m4_doseq_when_let_0]
              (if (chunked-seq? sorted-seq__)
                (let [sorted-chunk-next__ (chunk-first sorted-seq__)]
                  (recur (chunk-rest sorted-seq__) sorted-chunk-next__ (count sorted-chunk-next__) 0))
                (let [sorted-entry__ (first sorted-seq__)
                      k (nth sorted-entry__ 0 nil) v (nth sorted-entry__ 1 nil)]
                  (f v k)
                  (recur (next sorted-seq__) nil 0 0))))))))'''

def adapt(original, name):
    result = original
    result = lower_definition(result, name)
    if name in ('sorted-map', 'sorted-map-by'):
        pair = '(recur (nnext in) (assoc out (first in) (second in)))'
        if result.count(pair) != 1:
            raise ValueError('expected sorted map insertion loop')
        result = result.replace(pair, '''(if (next in)
           (recur (nnext in) (assoc out (first in) (second in)))
           (let [k (first in)]
             (throw (suss.bootstrap/error (str_ "No value supplied for key: " (if (nil? k) "null" k))))))''')
    if name == 'vals':
        result = result.replace('(when-let [mseq (seq map)]\n    (ValSeq. mseq nil))',
            '(let [__suss_when_let_vals_0 (seq map)]\n    (when __suss_when_let_vals_0\n      (let [mseq __suss_when_let_vals_0]\n        (ValSeq. mseq nil))))')
    if name == 'take-while':
        result = result.replace('''(lazy-seq
       (when-let [s (seq coll)]
         (when (pred (first s))
           (cons (first s) (take-while pred (rest s))))))''', '''(new LazySeq nil
       (^{:once true} fn* []
         (let [__suss_take_while_seq_0 (seq coll)]
           (if __suss_take_while_seq_0
             (let [s __suss_take_while_seq_0]
               (if (pred (first s))
                 (cons (first s) (take-while pred (rest s)))
                 nil))
             nil)))
       nil nil)''')
    if name == 'subseq':
        result = result.replace('''(when-let [[e :as s] (-sorted-seq-from sc key true)]
           (if (include e) s (next s)))''', '''(let [__suss_subseq_when_let_0 (-sorted-seq-from sc key true)]
           (when __suss_subseq_when_let_0
             (let [e (nth __suss_subseq_when_let_0 0 nil)
                   s __suss_subseq_when_let_0]
               (if (include e) s (next s)))))''')
        result = result.replace('''(when-let [[e :as s] (-sorted-seq-from sc start-key true)]
       (take-while (mk-bound-fn sc end-test end-key)
                   (if ((mk-bound-fn sc start-test start-key) e) s (next s))))''', '''(let [__suss_subseq_when_let_1 (-sorted-seq-from sc start-key true)]
       (when __suss_subseq_when_let_1
         (let [e (nth __suss_subseq_when_let_1 0 nil)
               s __suss_subseq_when_let_1]
           (take-while (mk-bound-fn sc end-test end-key)
                       (if ((mk-bound-fn sc start-test start-key) e) s (next s))))))''')
    if name == 'rsubseq':
        result = result.replace('''(when-let [[e :as s] (-sorted-seq-from sc key false)]
           (if (include e) s (next s)))''', '''(let [__suss_rsubseq_when_let_0 (-sorted-seq-from sc key false)]
           (when __suss_rsubseq_when_let_0
             (let [e (nth __suss_rsubseq_when_let_0 0 nil)
                   s __suss_rsubseq_when_let_0]
               (if (include e) s (next s)))))''')
        result = result.replace('''(when-let [[e :as s] (-sorted-seq-from sc end-key false)]
       (take-while (mk-bound-fn sc start-test start-key)
                   (if ((mk-bound-fn sc end-test end-key) e) s (next s))))''', '''(let [__suss_rsubseq_when_let_1 (-sorted-seq-from sc end-key false)]
       (when __suss_rsubseq_when_let_1
         (let [e (nth __suss_rsubseq_when_let_1 0 nil)
               s __suss_rsubseq_when_let_1]
           (take-while (mk-bound-fn sc start-test start-key)
                       (if ((mk-bound-fn sc end-test end-key) e) s (next s))))))''')
    if name == 'ES6EntriesIterator':
        result = result.replace('(let [[k v] (first s)]',
            '(let [entry (first s)\n            k (nth entry 0 nil)\n            v (nth entry 1 nil)]')
    result = result.replace('(js/Error.', '(suss.bootstrap/error')
    result = result.replace('#js {:value #js [k v] :done false}', '(cljs.core/js-obj "value" (cljs.core/array k v) "done" false)')
    result = result.replace('#js {:value #js [x x] :done false}', '(cljs.core/js-obj "value" (cljs.core/array x x) "done" false)')
    result = result.replace('#js {:value x :done false}', '(cljs.core/js-obj "value" x "done" false)')
    result = result.replace('#js {:value nil :done true}', '(cljs.core/js-obj "value" nil "done" true)')
    result = result.replace('#js {}', '(cljs.core/js-obj)')
    # These are pinned call-site macro expansions, not changes to live public functions.
    for name2 in ['<', 'inc', 'dec', 'zero?', 'neg?', 'pos?', '==', 'aget', 'aset', 'array']:
        result = result.replace('(' + name2 + ' ', '(cljs.core/' + name2 + ' ')
    result = result.replace('(nil? ', '(suss.bootstrap/nil? ').replace('(string? ', '(suss.bootstrap/string? ')
    result = result.replace('(identical? ', '(cljs.core/== ')
    for hash_fn in ['hash-ordered-coll', 'hash-unordered-coll']:
        result = result.replace('(caching-hash coll ' + hash_fn + ' __hash)',
            '(let [cached-hash__ __hash]\n      (if (suss.bootstrap/nil? cached-hash__)\n        (let [computed-hash__ (' + hash_fn + ' coll)]\n          (set! __hash computed-hash__)\n          computed-hash__)\n        cached-hash__))')
    result = result.replace('(doseq [[k v] coll]\n      (f v k))', DOSEQ)
    if name in ['PersistentTreeMap', 'PersistentTreeSet', 'PersistentTreeMapSeq', 'ValSeq']:
        result = result.replace('(-equiv this other)', '(suss.bootstrap/direct-protocol-call IEquiv -equiv this other)')
    if name in ['PersistentTreeMap', 'PersistentTreeSet']:
        result = result.replace('(-lookup coll ', '(suss.bootstrap/direct-protocol-call ILookup -lookup coll ')
    if name == 'PersistentTreeSet':
        # Clojure sets take exactly one key. ILookup still accepts a default.
        result = result.replace('\n  (-invoke [coll k not-found]\n    (suss.bootstrap/direct-protocol-call ILookup -lookup coll k not-found))', '')
    if name == 'PersistentTreeMap':
        # The complete pinned insertion method is shared by the three maps.
        methods = Scanner(result).all()[0].children
        method, = [m for m in methods if result[m.start:m.end].startswith('(-conj [coll entry]')]
        result = result[:method.start] + '(-conj [coll entry] (conj-map-entry coll entry))' + result[method.end:]
    if name == 'ValSeq':
        result = result.replace('(-first mseq)', '(suss.bootstrap/direct-protocol-call ISeq -first mseq)')
        result = result.replace('(-next mseq)', '(suss.bootstrap/direct-protocol-call INext -next mseq)')
        result = result.replace('(-val me)', '(suss.bootstrap/direct-protocol-call IMapEntry -val me)')
    if name == 'PersistentTreeSet':
        # Pinned direct JS callback accepts three passed kv arguments; highest
        # shorthand argument is %2. Retain ignored accumulator/value semantics.
        result = result.replace('#(or (contains? other %2) (reduced false))',
                                '(fn [sorted-acc__ sorted-key__ sorted-value__] (or (contains? other sorted-key__) (reduced false)))')
        # Any error ends the comparison, as Clojure catches Exception (#425).
        result = result.replace('(catch js/Error ex', '(catch :default ex')
    if name in ('INIT', 'START'):
        result = result.replace('(cljs.core/js-obj)', '(Unique.)')
    if name in ('PersistentTreeMap', 'PersistentTreeSet'):
        # JS iterator accessors were removed with the ES6 iterator classes.
        result = re.sub(r'(?m)^  \((?:keys|values|entries) \[coll\]\n    \(es6-[^\n]+\n', '', result)
    return result


def methods(raw):
    top = Scanner(raw).all()[0]
    result, section = [], None
    for child in top.children[3:]:
        if child.kind == 'atom': section = child.text
        elif child.kind == 'list':
            result.append({'section': section, 'name': child.children[0].text,
                           'arguments': raw[child.children[1].start:child.children[1].end]})
    return result

def complete_adaptation(original, name):
    """Apply the enumerated node adaptations to the pinned source."""
    adapted = original
    if adapted.startswith('(defn- ' + name + ' '):
        adapted = adapted.replace('(defn- ' + name + ' ', '(def ^:private ' + name + '\n  (fn ', 1) + ')'
    def chain(match):
        value = match.group(1)
        for field in match.group(2).split(): value = '(.' + field + ' ' + value + ')'
        return value
    adapted = re.sub(r'\(\.\. ([a-zA-Z-]+) ((?:-[a-zA-Z]+ ?)+)\)', chain, adapted)
    adapted = adapted.replace('(js/Error.', '(suss.bootstrap/error')
    adapted = adapted.replace('#js [key val]', '(cljs.core/array key val)').replace('#js [val key]', '(cljs.core/array val key)')
    adapted = adapted.replace('(nil? ', '(suss.bootstrap/nil? ').replace('(== ', '(cljs.core/== ')
    adapted = adapted.replace('(caching-hash coll hash-ordered-coll __hash)',
        '(let [cached-hash__ __hash]\n                   (if (suss.bootstrap/nil? cached-hash__)\n                     (let [computed-hash__ (hash-ordered-coll coll)]\n                       (set! __hash computed-hash__)\n                       computed-hash__)\n                     cached-hash__))')
    if name in ('BlackNode', 'RedNode'):
        adapted = adapted.replace('\n\n  (-invoke [node k not-found]\n    (-nth node k not-found))', '')
    adapted = adapted.replace('(-nth node ', '(suss.bootstrap/direct-protocol-call IIndexed -nth node ')
    return adapted.replace('(-assoc-n [key val] ', '(suss.bootstrap/direct-protocol-call IVector -assoc-n [key val] ')


def structure(text):
    top, = Scanner(text).all()
    fields = top.children[2]
    return {'fields': text[fields.start:fields.end], 'methods': methods(text),
            'protocol-markers': [c.text for c in top.children[3:] if c.kind == 'atom']}


def check_class(inventory, name, raw, adapted):
    expected = structure(raw)
    if 'node-structure' in inventory:
        fields = inventory['node-structure'][name]
        recorded = {'fields': fields['fields'], 'protocol-markers': fields['sections'],
                    'methods': inventory['node-method-inventory'][name]}
    else:
        recorded = inventory['class-structure'][name]
    if expected != recorded:
        raise ValueError(f'stale upstream class structure for {name}')
    if name in ('PersistentTreeMap', 'PersistentTreeSet'):
        expected['methods'] = [m for m in expected['methods']
                               if m['name'] not in ('keys', 'values', 'entries')]
    if name in ('PersistentTreeSet', 'BlackNode', 'RedNode'):
        # Only the extra invocation signature goes away. Preserve every
        # lookup and indexed arity, including the explicit default.
        args = '[coll k not-found]' if name == 'PersistentTreeSet' else '[node k not-found]'
        expected['methods'].remove({'section': 'IFn', 'name': '-invoke', 'arguments': args})
    if structure(adapted) != expected:
        raise ValueError(f'changed fields, protocols or method signatures for {name}')
