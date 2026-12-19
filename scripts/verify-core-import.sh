#!/bin/sh
# Check the shipped source, then run either the focused or full compatibility gate.
set -eu
cd "$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
case "$#:$*" in
    0:|1:--beta) ;;
    *) echo "usage: $0 [--beta]" >&2; exit 2 ;;
esac
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
python3 scripts/cljs_inventory.py --check
python3 scripts/cljs_reviews.py --check-public
python3 scripts/provenance.py
python3 scripts/core_import.py --check
python3 scripts/reader_core_catalog.py --check
if [ "$#" = 0 ]; then
    exec cargo test -p suss-cli --test cli_misc core_import:: --locked -- --test-threads=2
fi

python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/oracle.py --check
python3 scripts/clojure_test_suite.py
python3 scripts/clojure_test_suite.py overlap
scripts/verify-bootstrap.sh
exec cargo test --workspace --locked -- --test-threads=2
