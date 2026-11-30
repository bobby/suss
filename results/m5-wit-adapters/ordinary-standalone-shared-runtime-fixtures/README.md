# Shared runtime future/scheduler/invocation controls

All44 maintained tests pass in175.951s, with4,397 unchanged inputs/HEAD at
publishedf8d6a62a/compilerbcc0979d:7 future-storage,4 invocation-retirement,
5 invocation-scope and28 scheduler tests. No failures, ignores or filters.
These exercise the optional wake hook's null/noncomponent path, terminal state,
GC, scoped cancellation, ordinary queueing, cleanup and publication interruption.
The initial sparse-fixture build failure remains a separate retained failure;
the retry restores exactly the two tracked JSON files from the same HEAD.

Production async/runtime source, all four executed test files, both input JSON
fixtures and raw command/receipt/log are retained. artifact-identities.json
qualifies only explicitly recorded runtime artifacts: test-local wrappers/source
fragments without an artifact hook are not separately archived. Existing deliberate
raw-runtime fuel/trap/recovery controls remain their own contract; these do not
certify cross-component error recovery, replay or complete workspace acceptance.
