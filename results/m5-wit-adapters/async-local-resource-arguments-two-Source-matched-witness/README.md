# Interrupted duplicate argument-matrix command

This command was launched before its intended fixture edit applied. Its argument
helper input hash is exactly the same as the preceding unmatched-witness command;
the label is not evidence that the repair existed. The duplicate test process
was explicitly stopped with SIGTERM to avoid repeating the known observation-overhead
mismatch. Cargo exits 101 after 30.577 seconds, with 8,316 unchanged initial inputs
and HEAD at `2d956c1b` plus captured test edits. Four AOT/composition artifacts were
emitted. No complete runtime test result or successful lifetime/cleanup observations
are inferred. Process interruption is not graceful Store retirement or semantic
failure evidence. Exact raw command/log/source/artifact bytes are retained.
The subsequent actual matched-control edit and execution have their own capture.
