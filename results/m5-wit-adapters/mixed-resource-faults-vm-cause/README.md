# Real VM fixture API control

At eabb8031, exit101 in35.005seconds, all4280inputs/HEAD/prerequisites unchanged. The first three original native-error cases pass; the VM-read expectation fails because the core synchronous `call` API rejects this async-enabled Store: `store configuration requires that *_async functions are used instead`. It does not execute unreachable and is not VM-trap evidence. Later destructor/observed cases are unreached. A followup uses the required core call_async API through the bounded driver. Raw log and exact emitted bytes are retained.
