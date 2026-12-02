from pathlib import Path
import gzip, hashlib, json, re, subprocess, sys
p = Path(__file__).resolve().parent
subprocess.run([sys.executable, str(p / 'verify.py')], check=True)
r = json.loads(gzip.decompress((p / 'command.json.gz').read_bytes()))
a = json.loads((p / 'artifact-identities.json').read_text())
log = gzip.decompress((p / 'command.log.gz').read_bytes()).decode()
assert r['exit_code'] == 0
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out' in log
source = (p / 'executed-source/crates/suss-compile/tests/support/error_context_source_runtime.rs').read_text()
program = re.search(r'const SOURCE: &str = r#"(.*?)"#;', source, re.S).group(1)
schema = re.search(r'const WIT: &str = "(.*?)";', source, re.S).group(1)
for suffix, value in [('sus', program), ('wit', schema)]:
    assert (p / 'public-aot-inputs' / f'error-context-Source.{suffix}').read_text() == value
assert f'Source-sha256={hashlib.sha256(program.encode()).hexdigest()} WIT-sha256={hashlib.sha256(schema.encode()).hexdigest()}' in log
assert 'compiler-source-sha256=d1bdc825ce6e843da4e6b4aae7426f0b9094c8d73774c5e1f8b375f5bd6bf24c' in log
assert len(a['artifacts']) == 2 and not a['public_aot_profiles']
blobs = {row['name']: gzip.decompress((p / 'artifacts' / (row['name'] + '.gz')).read_bytes()) for row in a['artifacts']}
assert blobs['error-context-Source-observed-true.wasm'].startswith(blobs['error-context-Source-observed-false.wasm'])
for observed in ['false', 'true']:
    assert f'error-context-Source observed={observed} scopes=16 created-local-references=32 actual-canonical-drop-calls=32 invalid-cases=48 incoming-or-debug-buffers-live=0 Native-identity-while-Source-reference-live=true equal-message-distinct-contexts=true forwarding-does-not-move=true duplicate-close-noop=true independent-guest-retention-unassessed=true global-refcounts-unassessed=true' in log
compact = re.sub(r'\s+', '', source)
for check in ['assert_eq!(first,again,', 'assert_ne!(first,second,', 'drop(first);drop(again);drop(second);', 'healthy!(store.gc(None))', 'assert_eq!(healthy!(f.call(&mutstore,())).0,0)', 'Err(error)=>{drop(store);panic!', 'for scope in 0..16u32', 'for kind in 0..3']:
    assert re.sub(r'\s+', '', check) in compact, check
proof = dict(head=r['head'], seconds=r['seconds'], artifacts=2, exact_observer_prefix=True,
             scopes_per_artifact=16, created_local_references=64, actual_local_canonical_drop_calls=64,
             invalid_input_cases=96, Source_WIT_files_reconstructed=2,
             qualification='Actual Source construction/debug/forward/close runtime. Counters measure local references and canonical drop calls, not global refcounts or physical destructors. Native identity compares live Source-owned references. Independent guest retention, incoming SDK values, pending/cancellation, stress and full acceptance remain separate.')
(p / 'runtime-proof.json').write_text(json.dumps(proof, indent=2) + '\n')
print(json.dumps(proof))
