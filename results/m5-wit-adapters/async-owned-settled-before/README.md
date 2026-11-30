# Ready owned completion settlement before the fix

Actual exit101 in155.748seconds at c3f04472 plus the exact test edit in its input
receipt;4143inputs/HEAD/prerequisites unchanged. Fresh compiler704a0374. The test
first verifies that pending owned completion resolve/reject attempts throw without
changing Pending. A guest probe then proves Ready without claiming the payload.
A late source resolve attempt incorrectly throws instead of returning false; the
ordinary declared result reports the caught source guard error and the native
test fails. This is a semantic failure in a healthy Store, not an engine fault.
The original component actually executes and is retained; the observed variant
is unreached after that failure. Two other owned tests are filtered. This command
does not establish source-child cancellation success after the new assertions.
