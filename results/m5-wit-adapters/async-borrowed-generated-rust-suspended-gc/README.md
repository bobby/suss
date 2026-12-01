# Explicitly suspended generated Rust borrow/ownership GC control

The strengthened fixture passes in 69.970 seconds with 5,266 unchanged inputs/HEAD
at compiler d3750145, one pass and 46 filtered. Original/observed variants each
execute 16 overlapping pairs, disposing 128 physical Rust backings/64 I/O objects.
Each pair checks two callback-entry collections plus two additional native-gate
collections: after both operations have actually polled Pending, then after target
disposal while the unrelated sibling remains Pending. Source request/receiver and
moved/returned donor lifetimes survive both gates. Gate counters assert exactly
two per pair; the log's checked-Pending-GC summary now has direct post-suspension
witnesses. There are also 32 checked final collections. No production code changes.

The same independently decoded wide/Unicode/NUL, normal/typed/caught Source-error,
both-completion-order controls pass. Empty healthy observed canonical/journal/result
rows and all discovered drivers, bounded capacities and sibling disposal ordering
remain asserted. Six actual artifacts, one exact Source observer prefix, two exact
Rust/Source/Rust compositions and source/hash/raw command receipts are retained
before edits. Standalone verifiers pass. This explicit 16-pair control is separate
from the genuine default corpus, canonical cancellation and full workspace review.
