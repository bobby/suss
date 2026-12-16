# Actual analyzed source records

`Hir::source` retains an immutable `SourceAnalysis` for syntax actually analyzed
through the source pipeline: the reader or expansion form, three-way analysis
context, phase, namespace at entry and optional supplied source origin. This is
original compiler code; it imports no upstream implementation and adds no shipped
Java or JavaScript dependency.

Compiler-only lowering nodes explicitly have no source record. A function's
physical recurrence loop, receiver access, generated protocol helpers and private
runtime operations must not be presented as user syntax. A macro expansion keeps
the expanded form's record rather than overwriting it with the original call.
Expansion spans remain call-site provenance; they do not certify that the generated
syntax occurs in the original source text. Owned forms without supplied source
retain unknown origin. No source is evaluated to construct these records.

Executing binding regressions inspect actual `do` and arithmetic initializer
syntax and child records while independently checking that initializer effects
run once in Runtime and Macro Stores. Another regression executes an expanded
initializer, collects GC and decodes its number, then checks that the source record
contains the actual numeric expansion rather than the original macro call.

Source records now also retain immutable pre-analysis namespace catalogs, lexical
locals, fields, function scopes, actual name hints and resolved declaration facts.
A local namespace snapshot cache uses the environment's mutation generation only
within the current analyzer; it is not a cross-compilation artifact cache key.
Bindings and function scopes retain their actual declaration context. Source
function names record real variadic signatures before body analysis. A method
receiver retains its declaration namespace. Physical binding IDs stay unchanged.

Catch analysis exposes the real private payload parameter and the user catch alias
as separate source roles. The user alias remains physically the same catch ID,
but its logical role is `let`. Compiler-owned names avoid collisions with existing
source locals. An executing regression checks that the payload access uses that
real ID, catches restore scope correctly, and an initializer's retained namespace
and resolved declaration still describe the original value after redefinition.

Native form transport now allocates scalars and source arrays through the shared
runtime and constructs identifiers/lists through the compiler's actual `new`
path. Native bulk builders use captured canonical vector/map/node constructors,
including equal duplicate keys with the first key and last value retained. HAMT
keys use captured core hash/key comparison helpers; small array maps compare keys
without calling their hash protocols. `quote` constructs reader data
directly instead of compiling a fragment for each transported form. It uses the
compiler's existing bounded metadata normalization and identifier hash; it does
not evaluate metadata expressions or resolve source identifiers. All values are
rooted in their owning Store, including shared values, and foreign/reset handles
are rejected.

Four executing builder regressions check exact numeric bits and UTF-16 units,
shared identity after GC, duplicate keys, vector trie boundaries, Store/reset
checks, traversal limits and unchanged resident fragment/byte counts and external
handle counts. Transport charges traversal and UTF-16 reads to the operation
allowance rather than fixed node-count, nesting-depth or string-unit caps. Persistent set data initially failed explicitly; retained canonical
set support now has the separate evidence recorded in the compatibility inventory.
Unresolved reader prefixes still fail explicitly. The second-level vector stress fixture uses an
explicit 100,000,000-fuel allowance after the default allowance was exhausted.
That failed attempt remains failed validation; no fuel trap is called cancellation.

Source function facts now retain the actual validated methods before runtime
wrapper generation and duplicate fixed-arity elimination. Each method retains
its source parameter names, reader metadata and spans, variadic flag, and analyzed
body. Nested source functions have separate records. Queued native graph transport
shares one rooted `:suss/source-function` record between source ASTs and completed
catalog declarations; aliases do not acquire source function records merely
because their runtime value is callable. These fields are explicit compiler
extensions, not a completed portable `:fn-var` or method AST schema.
