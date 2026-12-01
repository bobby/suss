# Resource export guards after incoming borrowed exports

Actual PASS in 17.268 seconds with 9,683 unchanged inputs/HEAD a315cfe1 and
compiler 379cf2c. The complete target passes both tests, with zero ignored or
filtered cases. The local async method without selected pending imports still
rejects before Source Macro effects. The imported async borrowed root is now
supported: its unchanged deliberate throwing Macro reaches compiled invocation.
The old test incorrectly treated both profiles as unsupported call-scope cases.

The existing native synchronous resource-member runtime test also passes. It
checks exact selected imports/exports, two member aliases, resource-bearing
record retyping, physical Rust identity, moves, expired borrows, caught errors,
exact u64 and explicit single destruction. Its actual 3,979,918-byte component
and frozen inputs are retained. New optional artifact hashing only improves
capture; no production behavior changes.

All 263 production source hashes and the selected native incoming-borrow harness
hashes match the completed native default corpus. That earlier command certifies
its own a315 inputs and remains separate. The original failed CI target/log/tree
is retained under async-borrowed-export-resource-guard-ci-a315; it is not replaced
by this success. Whole final-head CI, independent Rust defaults and review remain
separate gates. Run python3 verify-guard.py for raw outcomes, exact source/artifact
bytes and both qualified phase/runtime profiles.
