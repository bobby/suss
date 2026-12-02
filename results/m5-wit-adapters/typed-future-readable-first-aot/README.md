# First readable-future AOT attempt

Actual command at 50629d88 plus the retained transport changes, compiler445de41b, exits101 in230.406s with6,702 unchanged inputs/HEAD. Rust compilation succeeds. The regression validates129 actual components, then the130th attempted profile (named async import with a nested future payload) fails generated-component validation: unknown type6/type index out of bounds. Later profiles are not reached. This is a real failing type-publication attempt, not216-profile success or program runtime support.

The capture preserves422 sources,260 exact attempted Source/WIT files and129 emitted components. The raw compiler diagnostics and final test failure remain unchanged. The next repair flushes late structural future declarations before canonical builtin references; no failing artifact is replaced by a passing one.
