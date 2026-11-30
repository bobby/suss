# Owned completion cleanup experiment

Actual four native-provider variants pass: 16 scopes EACH original/observed with both unclaimed and explicitly awaited/closed cleanup-created owners. Each scope drops exactly six physical backings and six operations, keeps an unrelated sibling pending, and observed allocations/journal/driver/leases return to baseline (lease cap2, native cap4). The initial duplicated progress text incorrectly repeats Pending-settlement/Ready-noop claims from the body-only profile; those guards are NOT part of this finally fixture. The terminal assertions and source receipt determine coverage; final consolidated test removes those unperformed claims.

Terminal command exit: 0; duration: 93.227s. Read the raw command receipt and log for the precise frozen source, changed-input list, implementation identity, assertions and reached coverage. Retained artifact bytes and any actual append-only observer prefix relationships are recorded in `artifact-identities.json`.
