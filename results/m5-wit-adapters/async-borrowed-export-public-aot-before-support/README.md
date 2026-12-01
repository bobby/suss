# Incoming async borrow probe: initial selected-path mismatch

The command exits 101 in 178.731 seconds with 4,425 unchanged inputs and HEAD
b85066e0. The Rust target compiles, then the selected-path assertion fails in the
first scalar/named profile: world-level use storage.{counter} introduces the
canonical storage provider beside the explicit maker alias. The probe mapped
only maker's three synchronous methods plus wait, while upstream selects both
providers' six methods plus wait. This is a test mapping omission.

No public file-AOT invocation, component, or program runtime case executes.
The failure is not evidence of an asynchronous lifetime refusal. Exact attempted
Source/WIT/probe/native-helper/SDK inputs and raw receipt/log are archived before
correcting the mapping. Standalone byte/source verification preserves exit 101.
The separate completed native imported-borrow default corpus retains its own
actual command, source and runtime outcomes.
