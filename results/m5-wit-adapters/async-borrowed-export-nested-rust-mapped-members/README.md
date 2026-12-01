# Initial independent recursive/member runtime control

Actual PASS in 100.849 seconds with 8,148 unchanged inputs/HEAD7863ffc1 at compiler
379cf2c; one pass, 58 filtered tests. Original/observed variants each execute
16 method pairs and 16 static pairs: 64 total, 128 caller backings/128 native I/O.
Source checks each leaf before/finally and caller checks each saved leaf expired
when its scope returns. Caller disposal preserves a Pending sibling. This initial
consumer lacks the later independent active-leaf probe before first release, and
its summary uses the earlier combined Pending-GC label. Exact executing helpers
assert both two entry and two post-Pending gate collections per pair separately.
Six artifacts/one prefix and exact SDK/source/compositions retain their own frozen
qualification. The stronger active-leaf command and SDK rebuild are separate.
Focused overrides do not establish defaults, zero async imports or full acceptance.
