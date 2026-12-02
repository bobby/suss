# Existing synchronous scope and later-argument guards after incoming async support

The actual unchanged guarded-import test passes at a6a8315b/compiler5917f74a:
33.342seconds;4,904 unchanged inputs/HEAD;one pass,49filtered. Native original/
observed variants each execute16scopes, disposing32backings/16I/O with16checked
Pending and16return collections. Each asserts16synchronous-scoped-owner refusals,
64later-argument refusals, actual borrowed receiver identity and close/move
protection before native entry. Scoped rejection still closes its scoped owner;
malformed later arguments do not transfer earlier owners. Healthy observations
retire within the asserted reusable slot bound.

Two actual components/one exact observer prefix and exact executing sources/raw
receipts/logs are retained and independently byte-verified. This is an explicit
16-scope affected control, separate from incoming async cancellation/allocator/
nominal/fault/default and full workspace/review acceptance. No production or test
change was needed after the positive incoming-scope controls.
