# SDK control component feature configuration failure

The actual filtered test exits 101 in 2.432 seconds at 6a6db3ad with all 6,066
inputs and HEAD unchanged. Rust compiles; the exact SDK provider/consumer compose
into a validated 431,647-byte component, SHA256
ec0832367032a2570d14d4b1b23b58556e74de532e9e31b3c0d10807af821f27.
The test engine then refuses compilation because cm-implements is disabled.
No Store is created and no SDK runtime mode executes. One test fails, one public
AOT regression is filtered. The exact component and 264 source snapshots are
archived before enabling the existing pinned feature in this host test engine.
No SDK lifetime, context identity or Suss implementation is established.
