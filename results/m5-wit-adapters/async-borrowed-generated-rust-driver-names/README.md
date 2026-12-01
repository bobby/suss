# Independent Rust caller and borrowed-method provider through Suss

The focused command passes in 72.679 seconds with 5,111 unchanged inputs and
HEAD at production compiler d3750145: one pass, 46 filtered. Both the original and
exact-prefix observed Source components execute 16 overlapping pairs through
independent pinned wit-bindgen 0.61.1 Rust caller/provider components. Actual
provider/Source/caller bytes are each nested unchanged; standalone reconstruction
checks both compositions, all SDK source hashes and the executing component hashes.
The earlier harness field-access compile failure is retained separately.

The provider's generated asynchronous method receives an actual borrowed self and
owning donor, checks both Rust heap id/address/value snapshots across genuine
externally released Pending I/O, and either returns the same donor or drops it
on a typed error. The Rust caller independently decodes wide values and exact
Unicode/NUL error strings. Four value cycles (5/7/3/4), two completion orders,
typed-error cycles (11/13), and caught Source-error cycles (3/7) vary separately.
Source guards verify donor aliases stay moved, receiver close is blocked while
borrowed, and returned donor ids/values agree. Source cleanup awaits receiver-loan
retirement and closes explicitly; caught Source errors also dispose the donor.

The Rust caller requires two live physical sibling resources after target
completion/disposal and before acknowledging its sibling's release. All 128
physical Rust backings and 64 native I/O objects retire across 32 pairs, with 64
checked Pending and 32 final collections. Observed canonical/journal/result rows
and the one discovered driver are empty after each scope, with journal/result
capacity bounded by 64/2. Unexpected native/VM errors consume the entire Store
before native-only diagnostics; no error path executes in this passing command.

Six actual artifacts, one Source observer prefix, exact source/command/log/input
receipts and two independent composition proofs remain retained before edits.
These explicit 16-scope controls are not 10,000-scope defaults, cancellation of
this Rust profile, or complete final-head workspace/review acceptance.

GC timing qualification: the original checked-Pending-GC label counts native wait
callback-entry collections. The first operation is already Pending during the
second callback collection. This command does not execute the subsequent explicit
post-Pending release-gate collections; those have separate focused/default receipts.
