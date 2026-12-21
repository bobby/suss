#!/usr/bin/env bash
set -euo pipefail

# Run the full Milestone 9 CSP / suss.core.async acceptance suite:
#   - M9-01 (#36): csp_channels
#   - M9-02 (#37): csp_go
#   - M9-03 (#38): csp_adapters
#   - M9-04 (#39): csp_corpus
cargo test --locked -p suss-compile --test async_runtime -- --test-threads=2 \
  csp_channels:: \
  csp_go:: \
  csp_adapters:: \
  csp_corpus::

# Check ownership and cleanup in the actual canonical component ABI.
exec cargo test --locked -p suss-compile --test aot_wit csp_reads_canonical -- --test-threads=1
