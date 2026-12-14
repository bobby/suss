# Default identity hashing

The default IHash extension uses the GC-owned identity adapter for reference
values. It has no special root object. Type-specific hash implementations take
precedence over this fallback.

The import recipe records the upstream core.cljs extension and its patch.
`tests/oracle/default-hash-cases.json` records Suss-specific behavior.
Run `python3 scripts/oracle.py --check` to check the corpus, then run
`cargo test --locked -p suss-cli --test cli_portable_data -- portable_default_hash`
to exercise dispatch, effect ordering and identity across garbage collection.
