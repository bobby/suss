# Owned completion regression fixture build failure

The command exits101 in131.485s with4,722 unchanged inputs/HEAD at635. Production
is unchanged fromEFA, but the new native test omits Linker's ResourceTable type
annotation, causing type inference errors. No tests/components execute; no owned
manual-completion runtime result is claimed. Raw commands, diagnostics and exact
source/test snapshots remain retained. The retry corrects only that test type.
