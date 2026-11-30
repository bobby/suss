# Ordinary standalone root export schemas

The selected test passes in22.947s with4,432 unchanged inputs/HEAD at f8d6a62a
plus retained test changes, compilerbcc0979d. Seventy-two native calls exercise
all ordinary value categories: signed/unsigned extremes includingu64::MAX and
9007199254740993, exact float bits, Unicode/NUL/scalars, flags/enums/variants,
nested lists/tuples/records/options/results, maps and fixed lists. Source uses
ordinary assoc/str/conj operations before independent native decoding. Six exact
selected callables, zero imports, indirect record arguments, distinct signatures,
zero parameters, void results, once-only initialization assertions and GC execute.
The actual component, test/helper sources and raw command/receipt/log are retained.

This is one unobserved root-world control, not named/canonical-interface,
concurrent/manual-completion/cancellation, generated Rust, 10,000-scope or complete
workspace acceptance. Five other tests are filtered. Their separate earlier
wake and shared-runtime/owned-cancellation controls retain their own sources.

GC qualification: this archived helper invoked `gc_async` but discarded its
Result. The recorded test success therefore proves invocation, not checked
successful GC. Raw source/receipt/log are preserved unchanged. Later controls
must propagate GC errors and consume a failed Store before Rust-only reporting.
