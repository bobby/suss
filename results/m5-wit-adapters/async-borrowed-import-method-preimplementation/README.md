# Pending imported borrowed-method preimplementation probe

Public file AOT rejects the desired asynchronous imported resource method in140.742s at compiler2fd805f4, with4257unchanged inputs/HEAD. Upstream resolution first confirms exactly one AsyncMethod with an implicit borrow<counter> self parameter and all three explicit import paths. The actual diagnostic is Asynchronous resource function lifetimes remain unimplemented. Zero components/Stores/runtime cases execute.

The intended Source future retains the owner while awaiting read-async, reads it synchronously afterward, then closes it in finally. This Source program is a proposed regression, not executed evidence for borrowed lifetime or cleanup. Exact example, public input files, selected compiler/carrier/journal sources, raw command/log and proof are archived before implementation. Complete mapping assertions prevent a malformed test setup from masquerading as the unsupported-feature result.
