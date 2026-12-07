# Portable vector trie prerequisites

Retain the complete VectorNode and nine private node/path/update declarations
from ClojureScript c4295f303100bbf5afac449242d30bca1126f1a1. The importer records
source hashes, explicit patches, original source artifacts and the EPL notice.
VectorNode is unchanged. Fixed private defn declarations use explicit def/fn
bootstrap patches; every source branch and recursive call remains present.
Private Var visibility and compiled upstream macros remain unfinished. No new
runtime primitive, host collection, field layout or ABI is introduced.

The first focused regression failed with the located compile diagnostic
`Unresolved Runtime name suss.core/pv-fresh-node`; after importing source, it passes.
The original development-only VectorFixture has only a cnt field so the pinned
helpers can execute their field reads before PersistentVector itself is retained.
It is a test fixture and is not shipped as a replacement collection.

The 29 cases in `tests/oracle/vector-trie-cases.json` are Suss-only since #597:
they call private core helpers, so they are "privileged" and evaluate as core,
and JVM Clojure has no public counterpart: `clojure.lang.PersistentVector` keeps
`tailoff`, `newPath`, `pushTail`, `doAssoc` and `popTail` as private or package
methods, and uses `Node` and array operations directly for the rest. Their expected values are Suss's own, pinned
when the corpus moved, and equal the earlier ClojureScript observations except
for three cases that redefine a helper with `with-redefs`: shipped core is
direct-linked, so the redefinition does not reach the helper's callers there.
These now return their trace check and their result check separately, so the
shipped value `[false true]` still checks the trie result.
`portable_vector_trie` checks the corpus in both phases, and runs the four
cases that use `with-redefs` on core evaluated from source, where the
redefinition is seen and every check is true. Nodes are
observed through identity, width, field reads and mutation effects. Tail counts 0/31/32/33/1024/1025, new paths through level 15,
existing/new insertion paths, recursive association and both removal branches
execute. Six native tests pass, including fragments separated by GC,
shallow clone ownership, unchanged branches, live helper exceptions19/23 and recovery. Independent review adds live helper
ordering, recursive pop preservation, collapse avoiding cloning and nil edit
probes. A throwing parent clone after successful child cloning leaves the old
path intact across GC and permits recovery.

82 Python tests, 115 strict import artifacts and review counts 206/859 checks pass. Required full workspace
baseline passes through final reader doc tests using the shared target, build jobs2,
--workspace --locked -- --test-threads=2. Existing explicit manual ignores remain.
Independent review found no significant production defect; final reviewed-head
CI remains required. Full PersistentVector, transient vectors, chunked iteration, public
collection protocols, collision nodes, maps/sets and M4/M7 acceptance remain open.
Next retain the required vector indexing/error and iteration/reduction dependencies,
then the complete PersistentVector and its source protocol methods.
