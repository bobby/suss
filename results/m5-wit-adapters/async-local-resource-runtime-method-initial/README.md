# Initial runtime harness did not yield to queued guest work

Actual FAIL in 23.691 seconds with 4,833 unchanged inputs/HEAD ee6f4570 plus
recorded test registration/helper inputs at compiler a46ca886. Rust compilation,
public file AOT, original component instantiation, two Source constructors and
synchronous caller reads execute. The host repeatedly polls two queued async
calls inside an immediately Ready poll_fn loop; it never yields store-driver
control. Its 32-iteration Pending witness fails with zero Native starts/polls/
returns/destructors. The whole Store is consumed before Native-only tracing.

One original artifact is retained. No actual suspended pair passes, and observed
cases are unreached. The later harness adds a queued guest read to yield, and
passes separately without production changes. This command remains a failure,
not runtime lifetime/cleanup or validation-only success.
