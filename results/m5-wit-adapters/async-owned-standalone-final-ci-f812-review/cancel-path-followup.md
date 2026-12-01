# Cancellation-path follow-up

The actual unchanged-production f812/compiler6df Source-cancel control passes all four original/observed x same/different-export configurations. This is genuine positive evidence and must be retained. It does not establish a parked, unsignalled driver immediately before cancellation: the fixture cancels as soon as both Source stage probes become true, while a startup/sibling private wake can still be written/pending. No actual deadlock is asserted by this follow-up.

Read-only static cross-check found no additional notification or Source pump in the public wrapper or synchronous export entry:

- `portable/stdlib/async.sus:29`: public cancel! delegates to the internal callable.
- `runtime_abi/async_library.rs:45`: cancel!'s only ownership guard is stream-operation-owned, which scans operation records without scheduling; then dispatches async-future-cancel.
- `runtime_abi/async.rs:2726`: a task selects async-task-cancel, whose accepted snapshot at1877 is not followed by notification or pumping. Its duplicate-request path returns false without notification. The separate raw future-cancel path does notify, but is not selected for a registered task.
- `portable/command/async_component.rs:886`: synchronous exports alias the ordinary synchronous adapter and canon-lift it directly. They do not enter the async driver.
- `portable/aot.rs:2426`: that adapter invokes the mapped Source closure and converts its declared result. `runtime_abi.rs:1650–1785` generic invoke only dispatches closure entries; it does not pump/notify.

The known static missing cancellation notifications therefore remain unexplained by a wrapper-level pump. Existing pending startup/sibling wakes are a plausible explanation for the PASS, not yet a demonstrated cause.

Deterministic parking evidence should show, immediately before cancellation, that both owned roots are still Pending; Source dispatch-needed is zero; and each live private wake row has written==0 (a pending unit read with no queued completion). Then issue public cancellation without resolve!/reject!, canonical event6, explicit Source pumping, or another newly runnable Source operation. Fixed quiet poll counts are useful to drain startup work but cannot alone certify that condition. For the observed artifact, also inspect whether cancellation enqueues Source work without changing the wake row to written==1; that directly distinguishes queue publication from canonical wake.

Current suss.async.wake-stats exposes only a live count. Its private rows/written fields cannot be reached by appending component aliases alone. A test-qualified read-only core observer can expose those fields while preserving every original production instruction, but must be described as an internally instrumented artifact, not an exact Source prefix. An original variant should retain independent execution and its own qualification. Stable remaining fuel across otherwise empty quiet turns can support quiescence, but should not substitute for missing private-channel evidence when practical to instrument it.

No Cargo/JIT/build, worktree edits or external mutation performed. Only this ignored review report was written.
