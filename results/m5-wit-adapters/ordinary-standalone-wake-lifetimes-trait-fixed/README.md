# Early-arm wake retirement failure

All five actual tests fail at compiler a12be3bd in 151.139s, with 4,315 unchanged
inputs/HEAD. Component validation passes, but Wasmtime traps because synchronous
future.cancel-read runs while its reader remains joined to a waitable set.
The early-arm change exposes this retirement path even for immediately Ready
bodies. Every failed Store is consumed before Rust-only error formatting; no
post-fault guest observation or replay occurs. Native original reaches its first
scope; later scopes and the observed native variant are unreached. No native
completion/retirement or stress success is claimed.

All actual artifacts, two exact nested source relationships, executed source,
observer helper and raw command/log/receipt remain retained. This corrects only
the missing fixture trait import from the previous compile failure; it does not
change production. The next fix must detach the private reader before synchronous
cancellation, then drop both ends before the invocation's waitable set.
