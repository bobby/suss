# Source-defined async resources: native defaults

The actual command at HEAD `9e1ea57fd80f54415ff760d5cd446fd5b3aae5a6`, compiler
`a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446`,
passes four selected tests with two filtered tests, exit 0, in 4,378.328 seconds.
All 6,555 initial inputs and HEAD remain unchanged. The actual live process has
no selected scope override; its executable hash, exact argv and cgroup are retained.

Twenty original/observed variants each execute 10,000 overlapping pairs: borrowed
methods, scalar owning parameters/results, and recursive static/freestanding,
named/canonical, Native-pending/zero-async-import Source-completion profiles.
The totals are 200,000 pairs, 400,000 caller canonical Source destructor calls,
240,000 Native I/O operations and 160,000 Source completions. Each recursive
variant checks 54,000 borrowed leaves active and expired (864,000 total).
Independent wide/Unicode/NUL values, normal/typed/caught Source results and actual
Source map identity retain their individual fixture qualifications.

Explicit GC categories are 240,000 wait entries, 400,000 Source destructor
callbacks, 400,000 actual post-Pending gates and 200,000 returns. Observed local
backing pools go 2→1→0 and reuse at most two slots; journals/results and every
private driver return to their asserted bounds. These counters do not measure
whole heaps/RSS or imported Rust allocation addresses. A separate fixed ordinary
Source future/doseq case returns 7 after Native iterations 11 and 22. Its Rust
embedding yields genuinely Pending so canonical CPU continuations can run; this
is not a production compiler repair or a Source-loop workaround.

`verify-defaults.py` first verifies frozen retained sources/artifacts, then checks
all twenty runtime summaries, genuine defaults and the live-process observation,
reconstructs eight actual Source/WIT profiles, and verifies 21 artifacts with ten
exact original/observed prefixes. Run `python3 verify-defaults.py` here.
`command.json.gz` and `command.log.gz` retain the exact command and raw result.

The independent generated Rust test and validation-only AOT test are filtered.
SDK defaults, Source/canonical cancellation/ACK, other owning/data profiles,
invalid-input/native-VM matrices, complete workspace verification, issue acceptance
and independent review are not established by this run. Earlier failed captures
remain separately qualified at their actual heads.
