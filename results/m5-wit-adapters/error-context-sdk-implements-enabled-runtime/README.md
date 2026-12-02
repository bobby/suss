# Actual pinned SDK error-context lifetime routes

The filtered runtime command exits 101 in 2.413 seconds at 6a6db3ad with all
6,337 inputs and HEAD unchanged. The exact SDK components compose into 431,647
bytes, SHA256 ec0832367032a2570d14d4b1b23b58556e74de532e9e31b3c0d10807af821f27.
The test engine enables async/error-context/implements and uses stackless calls.

Two SDK-only modes pass sixteen varied scopes each: retained incoming copies
with independently closed slots and live siblings (mode 0), and asynchronous
construction with independently decoded empty/Unicode/NUL debug messages (mode 2).
Three modes fail at scope zero with `unknown handle index 1`: synchronous
construction (1), synchronous relay (3) and asynchronous relay (4). Every mode
uses a fresh Store. A runtime error consumes its entire failed Store before
Native-only error traces; no guest diagnostic, cleanup, GC, recovery or replay
follows that uncertain failure. Later modes use distinct Stores.

Libtest reports zero passed, one failed, one filtered. The strict retained
outcome verifier passes only when it proves these exact mixed results, thirteen
SDK source hashes and both exact nested component bytes. It does not reclassify
failed routes as supported. Neither component contains Suss. Context identity,
global refcounts/destructor observations, Source APIs, stress defaults and
workspace acceptance remain unassessed. The scalar generation failure and
pre-Store cm-implements configuration failure retain their separate captures.
