# Existing authority controls: stale static-export expectations exposed

The actual two-target command exits101 in21.384seconds with4,995unchanged
inputs/HEADa6a8315b/compiler5917f74a. Two of three selected resource-target
controls pass; the static-export authority matrix stops at its stale expected
ordinary-export rejection for a synchronous member still mapped async. The actual
new diagnostic correctly rejects that asynchronous import mapping before Macro
effects. No component/Store/runtime executes. Cargo stops after this failed first
target, so the requested standalone target is unexecuted, not passed.

Exact failed test/compiler sources and full raw receipts/logs were archived before
updating expectations. The repair preserves the actual invalid mapping and
pre-Macro assertion. Borrowed static exports now receive positive Macro witnesses
rather than an obsolete unsupported assertion; the former static-to-method case
retains its real stale-mapping refusal. No production change is made by that repair.
