# Canonical caller confirms pending-source wakeup gap

Actual2PASS/1FAIL in84.754s, all4265 inputs/HEAD/tools
unchanged at5a7WIP/compilerde4e1670. Plain73 and nested source future73 pass.
The actual zero-host-import canonical guest caller starts the source subtask,
signals its completion through the selected synchronous export and waits for
return. The completed composition validates, preserves both caller core modules
and embeds the exact source once, but Wasmtime reports deadlock: event loop
cannot make further progress. Its failed Store is consumed before Rust-only
error reporting. No successful manual completion or scheduler wakeup is claimed.

All five actual artifacts, complete executed production/test/WAT snapshots and
raw commands/receipts/logs are retained. The earlier native accessor deadline is
a separate failed harness; this canonical deadlock requires investigating the
shared driver's empty waitable set when source work is waiting for an internal
completion. Returning a value on this path or relabeling the failure would not
satisfy the contract. A correct passive wakeup/lifetime solution remains required.
