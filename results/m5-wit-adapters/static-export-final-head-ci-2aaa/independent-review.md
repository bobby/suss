# Independent promotion review: PR #580

Reviewed candidate head `2aaa61e6bdc0a07dc81863e9f02d198e32cc89be` against parent #578 head `b771a4bdc39f4f9266e8c45d746211e78abe7c0a`, in the tracked-clean async-resource-static-exports worktree. No Cargo, JIT, guest execution, shared-cache writes, candidate source/docs/results/HEAD mutations or GitHub writes were performed. This ignored report is the only reviewer-created file.

## Findings

No outstanding actionable findings after the acceptance-evidence correction below. No implementation defect was identified. Promotion is supported for issue #579's bounded exported asynchronous static-resource profile at this exact head, subject to the primary agent's final unchanged-head/CI recheck. No merge is performed or authorized by this report.

### Resolved evidence-attribution finding (P2)

Location: issue #579 acceptance comment `7313612898`, item 1, and its ignored local draft `target/probe/579-acceptance-draft.md`.

The original item called `async-resource-static-exports-before-support/` an intentionally asserted public-AOT refusal. Its actual command selected zero tests (22 filtered) and its committed README explicitly labels it NONRESULT. That receipt cannot support acceptance criterion 1.

The actual unsupported regression is separately retained under `async-resource-static-exports-actual-baseline/`: exit 101, zero passed/one failed, frozen preimplementation compiler `6f1c0a9b`, after verifying all three import/six export paths and upstream AsyncStatic kinds. The exported-resource call-scope ownership guard rejects before producing a Source component; runtime and the later canonical-provider configuration are unreached. I independently verified its raw log hash, terminal receipt and exact output.

The primary agent corrected the existing acceptance comment and local draft without changing candidate HEAD. I independently reread the corrected GitHub comment: it now cites the actual failing baseline and explicitly distinguishes the zero-selection NONRESULT. This finding is resolved; no code change or CI rerun is warranted for the metadata correction.

## Implementation and acceptance assessment

Read AGENTS.md, the accepted design's WIT/async/verification contract, ROADMAP, relevant compatibility/runtime documentation, issue #579 acceptance and current Closes #579 PR body. This review does not infer completion of the umbrella M5 contracts.

The production delta recognizes AsyncStatic exports in selected-world schema checks and export partitioning, retains canonical resource/provider and borrowed-signature guards, and publishes resource members through the existing nested interface retyping pattern. The wrapper imports actual parent types/functions, names resource declarations before member signatures and substitutes imported nominal identities. Its synchronous caller now delegates to the same resolved-function helper. I checked the wrapper function/type/instance index accounting, live named type closure and publication ordering. There is no duplicate carrier, resource representation, move journal or cleanup implementation.

Inspected exact upstream kind/path mappings and selected public surfaces; two exported aliases with named and canonical imported providers; complete pre-Macro declaration/mapping/namespace/borrow/endpoint checks and supported Macro witnesses; initialization authority and seals; physical native id/address/u64 values; nested ordinary/owned payloads and typed/caught Source outcomes; source argument evaluation order and all-argument alias validation; paired valid/invalid actual allocator-entry counts; explicit caller disposal and Source finally cleanup; Source cancellation and canonical event6 protocols while unrelated siblings remain Pending; Ready first-outcome preservation and unclaimed-result retirement; fatal native/VM Store consumption before native-only trace inspection, including sibling backing and no guest recovery/replay.

The nominal-provider fixture explicitly tests different interfaces/resource types with independent native wrappers. It does not claim to cover two generative instances of one interface. The canonical cancellation profile explicitly imports both storage and a static namespace provider, uses both from Source and does not instantiate namespace marker owners. Its limitations are preserved. The pinned independent Rust consumer performs actual resource-associated asynchronous make/relay/consume and Rust drop through both selected Source aliases; its heap/RSS is not bounded by the Suss lifetime counters.

The separate nine executing local command selections cover twelve static-export tests. Their initial 80,000-scope owning/data command, nested 40,000-scope defaults and generated-Rust 40,000 calls retain their own frozen source/compiler identities and observer qualifications. They are not an invented whole-34-test local run. Complete current-head 34-test execution is established by CI.

## Independent evidence verification

- Independently decompressed and SHA-256 checked the ten preaudited local command/log receipts and all **66 actual logged artifacts**. The initial empty-selection command remains a NONRESULT. Separately audited the actual failing public-AOT baseline described above.
- Verified exact Source observer prefixes, all four Source/Rust compositions with exact generated consumer and Source bytes, and all four event6 exact Source embeddings. Outer compositions, counted code and fault variants are not treated as append-only production observers.
- Independently reconstructed all three VM patch comparisons. Each changes exactly one top-level Core module, its Code section and one function body, adding one real `unreachable` byte while retaining every other original instruction/function/module. Measured insertion offsets are **29, 10 and 44** for serialization, lift-before-receipt and returned-free.
- Independently compared all **12 allocator patches** across four provider/observer configurations. Each of the three selected Core modules per configuration retains all original functions/instructions except its intended seven-byte counter prefix (`global.get 4; i64.const 1; i64.add; global.set 4`), with one appended getter/type/function/global/export. The unchanged Source lifetime observer is installed before these code-changing counters.
- Independently compared canonical cancellation callers with the checked templates: **both exact top-level caller Core modules are retained in all four compositions**.
- Verified all **eleven pinned Rust fixture source hashes** and exact core/component size/hash identities against its manifest. Build/componentization and runtime evidence remain distinct.
- Independently audited all ten raw gzip CI logs for run **46614416819**, including their SHA-256 hashes. Every successful integration partition's actual `Running tests/...` lines match its complete disjoint plan; the union equals all **410 locked workspace metadata integration targets**, without duplicates or omissions. Totals are **2,650 passed, 14 existing ignores, zero failed/filtered**.
- The complete **34-test owned-resource target** passes at unchanged defaults in **11,073.61 seconds**, and the complete **12-test ordinary standalone target** passes. The ten required jobs, including final aggregate, all succeed.
- Independently fetched actual checkout commit `e7e99c51801b189b30a6523ce5d64dfc03c92939` through the GitHub API and compared its full tree with the local reviewed head: both are **`61e3d5c8b9a92b00f02b3a0c73c61a40b05c92c5`**.
- Independently summed foundation raw Rust summaries: **355 passed, two existing ignores, zero failed/filtered**. The four bootstrap tests are included in that 355, not added twice. The successful bootstrap script hash equals the exact current source, requires Java and Node absent, reproduces macro/runtime artifacts twice, compares them and verifies identity; inventory/scanner/static checks also succeed.
- Compared prior `b69481ab1e89da2964040b770d89753ba62d3924` with current 2aaa: only the inherited timeout increase and retained #578/#580 timeout evidence paths differ. All prior compiler/test/docs/artifact blobs are conserved. The actual earlier timeouts remain failed/unfinished captures, and complete selection, stress defaults and four-job concurrency are preserved.
- `git diff --check` on the implementation/docs/fixture delta is clean. Candidate worktree remained tracked-clean at the exact reviewed head.

## Limits

Read-only source/evidence review audited existing actual executions rather than rerunning builds or guests. The evidence supports imported-provider asynchronous static exports, owning and ordinary supported data, selected aliases and the explicit profiles above. Borrowed asynchronous methods, local resource implementations, task-spanning lexical scopes, public typed endpoints, other unassessed provider/cancellation combinations and broader M5 requirements retain separate acceptance work. Source canonical/journal/driver/lease bounds do not measure complete Rust guest heaps or process RSS. Promotion and merge remain actions for the primary agent/user; this review performed neither.
