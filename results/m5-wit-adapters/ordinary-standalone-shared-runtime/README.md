# Shared-runtime fixture preparation failure

The command exits101 in0.808s at clean publishedf8d6a62a, with4,391 unchanged
inputs. No tests execute. This sparse worktree omitted two tracked M12 JSON
fixtures included by runtime_async_scheduler; Cargo cannot build that target.
The raw command, exact missing paths and compiler diagnostics remain retained.
The retry restores exactly those two files from this worktree's HEAD, without
changing test code or production. No runtime compatibility result is claimed.
