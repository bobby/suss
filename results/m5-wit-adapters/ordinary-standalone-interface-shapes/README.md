# Interface fixture mapping failure

The selected test fails in19.723s with4,450 unchanged inputs/HEAD at f8d6a62a
plus the retained test changes, compilerbcc0979d. Its root profile executes72
successful native calls and retains the actual component. The named-interface
fixture then passes slash-delimited paths instead of the supported instance#member
mapping syntax and is rejected before compilation. No named-interface artifact
or runtime result exists; canonical-interface profile is unreached. Production
is unchanged. The next run corrects only the fixture's mapping separator.

GC qualification: this archived helper invoked `gc_async` but discarded its
Result. The recorded test success therefore proves invocation, not checked
successful GC. Raw source/receipt/log are preserved unchanged. Later controls
must propagate GC errors and consume a failed Store before Rust-only reporting.
