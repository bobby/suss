# Structured SDK control owned-string fixture failure

The actual build exits 1 in 0.311 seconds at 6a6db3ad with all 5,524 inputs and
HEAD unchanged. The structured result bypasses the earlier scalar post-return
proc-macro assertion, and the Rust provider compiles. The consumer then fails
E0308: the generated async make import requires an owned String; the fixture
passes &String. No standard componentization, archived component/core artifact,
composition or runtime case follows. The raw command and 261 source snapshots
are archived before changing that fixture argument. This is not SDK runtime
support or Suss acceptance.
