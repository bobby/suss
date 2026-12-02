# Initial owning-result error-message expectation

Actual FAIL in 60.935 seconds with 9,152 unchanged inputs at HEAD eea0c976/
compiler379cf2c. The original safe new-owner path passes and the original direct
borrowed-as-owning return is rejected, but the harness expects the Source payload
in the rendered error. Wasmtime instead reports an uncaught component exception.
The Store was already consumed before native-only inspection. One component is
retained; nested and observed cases are unreached. This failed command is not
counted as acceptance. The corrected harness checks the actual resource guard's
parsed core export, first native backtrace function index and module instead.
