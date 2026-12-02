# Source-defined resources under Native/VM failures

Actual HEAD0d5 plus captured new fixture/registration edits, unchanged compilera46.
One test passes,nine filtered,exit0 in247.108seconds with5586unchangedinputs/HEAD;
actual harness runtime230.12seconds. Four healthy controls distinguish normal and
caught Source outcomes and execute four real caller canonical Source destructors.

Ten failed Stores execute original/observed Native-operation errors, Native errors
inside explicit Source cleanup destruction, and actual export-WRITE/import-READ/
returned-FREE VM traps. Both borrowed local calls genuinely enter Pending first;
target10 alone is released. The entire failed Store is consumed before Native-only
traces. All20Native I/O guards drop; no Source catch/recovery/diagnostics/GC/replay
follows error. Only two explicit cleanup-resource456destructor attempts occur in
fatal runs; callers' Source destructors never execute. Store heap retirement is
not counted as Source destruction or imported physical Box disposal.

`python3 verify-faults.py` verifies166frozen sources,13artifacts,six exact prefixes,
Source/WIT hashes, every healthy/fatal trace and entry count. Each of three VM
patches changes only one core function by one inserted unreachable byte, preserves
all other original instructions/functions/modules, and matches the actual first
trap frame to the reported injected function. Explicit source/driver/canonical
bounds are healthy controls; they do not measure whole heaps/RSS after fatality.

The first attempt reaches an inherited exact-one-driver assertion in observed
healthy setup and never enters the fault loop. It remains a failed capture. A
fixture-specific exact-two-driver check repairs setup without changing shared
helpers, Source/WIT or production compiler code. This fixed native matrix does
not establish SDK/default/input/owning-Ready/full-workspace/issue/review acceptance.
