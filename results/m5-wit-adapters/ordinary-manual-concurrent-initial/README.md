# Concurrent completion fixture parse failure

The actual selected test exits101 in5.996s with4,235 unchanged inputs/HEAD at12bc.
Rust compilation succeeds, but the newly added Source fixture omits a closing
parenthesis in work. Public file AOT rejects it as an unclosed collection before
component generation. No component, runtime, concurrency or cleanup result is
claimed. Raw command/receipt/log and complete executed helper/source remain.
The next run corrects only that fixture delimiter.
