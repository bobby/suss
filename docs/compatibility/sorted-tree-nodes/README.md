# Complete sorted node source authoring

Authoring checkpoint based on `5e29a17ee67e6a713c19f080677e2192d2706618`,
following `/private/tmp/suss-m4-full-sorted-plan.md`. This retains complete pinned
balance-left/right/left-del/right-del, tree-map-kv-reduce, BlackNode and RedNode
from CLJS `c4295f303100bbf5afac449242d30bca1126f1a1`. Every original field,
Object/protocol method, arity, branch and invariant rejection remains. Exactly
seven declarations are appended to the unchanged ordered 363 recipe selections;
370 selections produce 374 importer files on its original base. On the rebased M4 branch, the shared base has 363 selections before the seven node forms. All seven reviews remain in-progress.

`provenance.json` binds complete original ranges/bytes and adapted hashes. The
shared EPL license is `runtime/core-import/epl-v10.html`; NOTICE and original
forms/macros are retained here. `dependency-ledger.json` lists every node field, marker, method
and protocol, selected dependencies, all targets in the complete anonymous parents,
call-site binding behavior and remaining prerequisites. Anonymous parents have
source-stanza receipts, never invented declaration IDs.

Adaptations expand private defn, ordered nested field chains, owned Array literals,
canonical Error allocation, immutable nil/strict comparison macro paths, and the
entire caching-hash algorithm. Cache reads occur once; any nonnil value including
zero/false returns without a callback. A nil cache calls the live ordered hash
function once and stores only a successful result. Existing node methods and
protocol bodies are retained rather than removed for unsupported host bridges.

Two compiler prerequisites are authored. Object declarations and method calls
apply the same hyphen-to-underscore munging; raw named properties and remaining
munging characters keep their explicit unsupported boundary. The private
`suss.bootstrap/direct-protocol-call` supports canonical IIndexed/-nth and
IVector/-assoc-n nominal calls only. It resolves stable method keys, evaluates the
receiver once, captures its actual live method before argument effects, then
invokes with the portable explicit receiver. This preserves the pinned typed
node lookup/invocation and vector assoc-n calls without adding a mutable public
dispatcher dependency. It reuses existing object-descriptor/protocol-method-get
ABI exports; it does not claim general hint inference, IFn physical conventions
or native protocol fallback support. Public -with-meta, comparison/reduction/hash
helpers and other original live dependencies remain live.

The entire seven-target IComparable parent is expanded into seven ordered complete
registrations in the after-loader: Symbol, Keyword, Subvec, PersistentVector,
MapEntry, BlackNode and RedNode. Predicates, live delegates and rejection branches
remain. Error formatting performs the original ordered live str_ calls for x/y,
then joins the original four pieces, preserving arbitrary rebound return values
and later conversion effects. The sequence verifier rejects missing, reordered,
duplicate, invented or changed stanzas. No five-target substitute is installed.
This registration is source authoring, not an executing native claim.

The complete ES6 setup parents and full printer parent are retained. ES6 Symbol
keys/prototypes/physical this, remaining printer targets, general macro completion
and future PersistentTreeSet typed Error catch remain explicit prerequisites.
No ES6 setup or new node printer registration is installed by this checkpoint.

## Oracle

`tests/oracle/tree-node-cases.json` holds 87 cases that `scripts/oracle.py`
records (#597); `portable_sorted_tree_nodes` checks them in both phases. Ten run
on JVM Clojure 1.12.6: five public `compare` cases, and five that check the
public map-entry behaviour of a sorted map's entries. The rest are Suss-only and
evaluate as core, because they probe BlackNode, RedNode and their balancing and
reduction helpers, which are private to `suss.core`, as JVM Clojure's are
private Java classes. They cover:
- insertion and deletion branches and invariant errors
- node entry, vector and protocol paths
- recoloring and child sharing
- ordered reduction and preserved reduced wrappers
- operand order
- hash caching: a cached zero or false, and a key whose hash throws
- rejecting comparison with a non-node

The separate 52-case raw corpus is folded in. The cases that rebound a core var
(`hash-ordered-coll`, `compare-indexed`, `str_`) and expected core to see it are
gone, since Suss core is direct-linked, as JVM Clojure's is (#278).
