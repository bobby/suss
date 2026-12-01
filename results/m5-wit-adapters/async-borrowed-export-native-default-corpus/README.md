# Complete native incoming-borrow corpus at genuine defaults

Actual PASS in 2,494.201 seconds with 9,448 unchanged inputs/HEAD a315cfe1,
compiler 379cf2c: all 11 selected native tests pass, with zero failures/ignores
and 50 other tests explicitly filtered. All 18 stress variants use their
unmodified 10,000-scope defaults: 180,000 overlapping scope pairs. A direct live
process observation records zero inherited SUSS_*_SCOPES settings and the exact
native argv, executable digest, cgroup and head. The selected harness sources
contain no environment setters. Other environment values are not retained.

Coverage includes six scalar-root/implicit-receiver variants, eight recursive
freestanding/static × named/canonical × original/observed variants, two zero-
async-import variants and two Source-child cancellation variants. Stress totals
are 360,000 caller-only physical disposals, 330,000 native I/O retirements,
40,000 Source completions and 10,000 awaited cancellation cleanups. Every recursive
variant checks 95,000 saved borrowed leaves active and expired before native
entry. All eight independent cancellation shapes run 1,250 times per variant.
Typed/caught Source errors, exact wide/Unicode/NUL values, projected assoc/conj
reports, post-Pending GC, independent expiration, disposal with a Pending sibling
and every private driver/boundary bound execute.

Fixed matrices stay separate from those stress totals: 18 paired invalid-input
rows per original/observed variant; 16 actual canonical cancellation/ACK cases,
including four measured Ready/unclaimed cases; two safe new-owner results and
four rejected direct/nested borrowed-as-own result Stores; plus four healthy and
ten fatal native/VM cases. Failed Stores are consumed before native-only traces.
Physical Store teardown is distinct from canonical caller destruction. Source
cancellation never releases its canceled native body; loans and cleanup drain
before scope expiration, preserving the unrelated Pending sibling.

Fifty actual artifacts and 18 exact Source prefixes verify. Standalone profile
verifiers reconstruct four allocator core patches, three one-byte VM traps, two
exact canonical caller/Source compositions with the new caller cores conserved,
and the resource guard export/first native failure frames. All 140 retained
source files match the initial frozen receipt. All 263 compared production input
hashes match the prior owning-result capture.

Run python3 verify-defaults.py for the raw outcomes, complete native test/artifact
sets, actual default counts and per-profile proofs. Three generated Rust tests
and all other integration targets are explicitly excluded. This does not prove
independent Rust defaults, whole workspace, issue completion or review acceptance.
Boundary counters do not measure whole heaps or RSS. The separately retained
failed CI resource-export guard is not repaired by these native passes; its
subsequent focused correction has its own source and result qualification.
