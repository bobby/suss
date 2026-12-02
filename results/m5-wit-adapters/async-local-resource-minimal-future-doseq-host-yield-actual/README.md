# Actual host-yield control passes without a compiler change

Actual PASS at9c2d0512 plus recorded Native harness edit,unchanged compilera46 and identical Source/WIT digests to the failed status control. One test passes,three filtered. Adding a real Pending-once host yield lets Wasmtime execute queued canonical continuation callbacks. Native iterations11/22,after-loop marker99and Source result7all execute. All231compiler Rust source hashes equal the failed control. Actual components retain separate hashes; their bytes are not asserted identical.

The earlier Ready-only polling harness starves canonical scheduling. The intended-but-uncalled helper command is explicitly not this control. All failures remain separately archived. Run python3 verify.py; read host-yield-proof.json for the source/command qualification. This establishes host scheduling for the minimal ordinary loop, not local resource lifetime/cleanup/default or whole-workspace acceptance.
