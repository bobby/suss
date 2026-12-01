# Initial private canonical wake channel

All three focused tests pass in 222.344s, with 4,281 unchanged inputs and HEAD
5a7be07b plus the retained implementation snapshot, compiler 81c81e40. The exact
zero-host-import canonical caller starts source work, settles the completion
through a synchronous export and returns 77. Plain and nested-future bodies return
73. The earlier canonical deadlock and native driver deadline remain failures in
their separate captures. This is the first successful canonical manual-completion
control; it does not establish native caller, concurrency, cancellation or stress
acceptance. Five actual artifacts and complete executed source snapshots remain.

The private future<void> endpoints carry wake signals only. A source settlement
or queue publication signals currently armed drivers without evaluating their
continuations inline. The shared driver recognizes the canonical future-read
event and retires both endpoints before dropping the invocation waitable set.
This initial implementation arms immediately before WAIT. A follow-up must arm
before pumping/polling as well, to cover work queued during a final poll and
prevent a lost wake. No full correctness or milestone completion claim is made.
