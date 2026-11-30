# Root, named and canonical ordinary export schemas

The selected test passes in54.175s, with4,468 unchanged inputs/HEAD at f8d6a62a
plus retained test changes, compilerbcc0979d. Actual root, two named aliases of
one interface and a versioned canonical interface all validate and execute with
zero imports. Native calls:72 root,144 named and72 canonical,288 total.
Interface exports retain exactly their selected bags, six callable members and
four named types; no private interface type leaks into the world root. All root
callable names match the selected world. Each export alias reuses one source
initialization, with source marker assertions during every async call.

All ordinary value categories execute through Source assoc/str/conj and independent
native decoding: exact signed/unsigned extremes (includingu64::MAX and2^53+1),
float bits, Unicode/NUL/scalars, flags/enums/variants, nested records/tuples/lists/
options/results, maps and fixed lists. Zero parameters, void results, distinct
multi-argument signatures, indirect records and GC after each successful scope
execute. Three actual components, complete helper/test/source snapshots and raw
command/receipt/log remain retained. The earlier slash-mapping fixture failure
is separately qualified; the fix changes only that separator to instance#member.

This selected unobserved control filters five tests. It is not a whole-current-
target, observed multi-driver lifetime, concurrent/manual completion/cancellation,
generated Rust,10,000-scope or workspace acceptance claim. Those gates retain
their own exact sources and command qualifications.

GC qualification: this archived helper invoked `gc_async` but discarded its
Result. The recorded test success therefore proves invocation, not checked
successful GC. Raw source/receipt/log are preserved unchanged. Later controls
must propagate GC errors and consume a failed Store before Rust-only reporting.
