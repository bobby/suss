# First incoming async scope patch: rejected generated modules

The actual Rust target compiles at compiler f844a625. The eight public file-AOT
probes all fail: four root scalar/nested profiles reach generated core validation
and reject an i32 temporary assigned to an eqref local; four method/static
profiles reach a remaining exported-function-kind guard. Exit101;179.894seconds;
4,508 unchanged inputs/HEAD1661a576;one failed test,49 filtered;zero artifacts or
program runtime. This is failed initial implementation evidence, not acceptance.
Exact inputs/logs were archived before the local-type and kind-guard repair.
