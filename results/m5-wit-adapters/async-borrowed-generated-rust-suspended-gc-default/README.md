# Generated Rust borrowed-method defaults with explicit suspended GC

The command passes in 282.117 seconds with 5,343 unchanged inputs and HEAD
b9e581eb at production compiler d3750145: one pass, 46 filtered tests. No scope
override is set. Each original/observed variant executes 10,000 overlapping pairs
through independent pinned generated Rust caller/provider components and exact
public Source AOT. Across both variants, 80,000 physical Rust resource backings
and 40,000 native I/O objects dispose exactly once.

Each pair checks collections at both native callbacks plus two explicit release
gates: after both operations have genuinely polled Pending, then after target
disposal while the unrelated sibling remains Pending. The asserted gate counter
is two per pair: 40,000 actual post-suspension collections overall, in addition
to 40,000 callback-entry and 20,000 final collections. Physical borrowed receiver
and moved/returned donor snapshots survive suspension. Rust requires target
resources to dispose before acknowledging release of the two-resource sibling.

Independent wide-value cycles 5/7/3/4, typed-error cycles 11/13, caught Source-error
cycles 3/7, both completion orders and exact Unicode/NUL strings execute. Healthy
observed canonical/journal/result roots and the one discovered driver empty after
every pair; journal/result capacities remain bounded by 64/2. No production code
changes. Failure paths consume the entire Store before native-only diagnostics;
this passing corpus executes no native/VM error path or cancellation profile.

Six actual executing artifacts, one exact Source observer prefix, both exact
Rust/Source/Rust component compositions, SDK source/byte hashes and frozen raw
command/source receipts are retained before edits. Standalone verifiers check
actual default scope selection and counts. The earlier callback-entry-only
default corpus and focused strengthened control remain separate receipts. This
is not complete current-head workspace/review acceptance.
