# Source-local resource later default corpus

The actual six-test command exits 0 in **5,870.390 seconds** at
`d09cc36598f7e65e64984c5943b57dad774bcc4f`, compiler
`a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446`.
All 9,110 captured inputs and HEAD remain unchanged. Libtest reports **6 passed,
0 failed/ignored, 11 filtered**. Every selected scope override is explicitly unset;
the exact live process, executable, cgroup, environment and six-test selection
are retained separately. Each of 22 variants executes 10,000 overlapping pairs.

| Profile | Variants | Pairs | Caller canonical Source destructors | Source explicit destructors | Imported physical Box destructors | Native I/O | Source completions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Source cancellation: body/new cleanup/entered cleanup, original/observed | 6 | 60,000 | 120,000 | 0 | 0 | 160,000 | 0 |
| Distinct local types with imported backing, original/observed | 2 | 20,000 | 40,000 | 0 | 40,000 | 40,000 | 0 |
| Explicit Source disposal, original/observed | 2 | 20,000 | 0 | 40,000 | 0 | 40,000 | 0 |
| Ready/unclaimed owning results, original/observed | 2 | 20,000 | 40,000 | 0 | 80,000 | 40,000 | 0 |
| Nested owning records, original/observed | 2 | 20,000 | 40,000 | 0 | 0 | 40,000 | 0 |
| Independent owning Rust caller: free/static, Native I/O/Source completion, original/observed | 8 | 80,000 | 160,000 | 0 | 0 | 80,000 | 80,000 |
| Total | 22 | 220,000 | 400,000 | 40,000 | 120,000 | 400,000 | 80,000 |

These are 440,000 actual Source destructor calls, with canonical caller destruction
and explicit Source destruction counted separately. Imported physical Rust Box
destruction retains its own qualification. The owning SDK consumer checks exact
wide integers, Unicode/NUL strings, nested packet fields, returned Source identity,
expired owning aliases and first destruction with a Pending sibling. Source-local
backing map identity is independently asserted; a Rust resource provider does not
substitute for the Source implementation. Healthy per-profile canonical memory,
journal, operation, lease, driver, loan and local pool observations meet their
asserted bounds. These counters do not measure whole heaps/RSS.

`verify-later-defaults.py` actually passes after archival. It first verifies the raw
receipt/log and enumerated source inputs, then checks all six retained profile
validators against the same actual combined log. It verifies 191 exact source
snapshots, 19 artifacts, seven exact Source observer prefixes, four exact
Source/Rust-consumer compositions, seven reconstructed Source/WIT profiles and
eight owning-SDK source hashes. It does not manufacture separate per-test command
receipts. The generic byte verifier alone does not establish runtime acceptance.

The eleven unselected tests, earlier native and borrowed-SDK defaults, fixed
argument/Macro/canonical-cancellation/fault matrices and their original failed or
unreached commands retain separate captures. This run is not complete workspace
verification, independent review or issue/milestone completion. It makes no
production change. Re-run the standalone verification with:

```sh
python3 results/m5-wit-adapters/async-local-resource-later-default-corpus/verify-later-defaults.py
```

The exact executing command and all environment qualifications are in
`command.json.gz`; `actual-test-selection.json` and
`live-default-process-observation.json` establish the actual live default selection.
