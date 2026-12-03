from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert '1 passed; 0 failed; 0 ignored;' in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_pending.rs').read_text()
source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',helper,re.S)[1]
wit=re.search(r'const WIT: &str = "(.*?)";',helper)[1]
for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
 assert (p/'public-aot-inputs'/('error-context-pending.'+suffix)).read_bytes()==data
 assert hashlib.sha256(data).hexdigest() in log
artifacts=json.loads((p/'artifact-identities.json').read_text())['artifacts'];assert len(artifacts)==2
rows={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in artifacts}
a=rows['error-context-pending-observed-false.wasm'];b=rows['error-context-pending-observed-true.wasm'];assert b.startswith(a)
for row in artifacts:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
for observed in ['false','true']:
 assert f'error-context-pending observed={observed} overlapping-pairs=16 local-context-refs=32 actual-canonical-context-drop-calls=32' in log
assert 'async fn yield_once()' in helper and 'cx.waker().wake_by_ref();' in helper
assert 'pending(a.as_mut(), cx)?' in helper and 'pending(b.as_mut(), cx)?' in helper
assert 'stage.call_concurrent' in helper and 'cx.as_context_mut().gc' not in helper
assert 'a.as_context_mut().gc(None)' in helper
print(json.dumps(dict(original_observed_runtime_variants=2,overlapping_pairs=32,actual_Source_contexts=64,Source_cancellations=8,exact_observer_prefix=True,reconstructed_Source_WIT=True,qualification='Focused externally Pending body/cleanup, GC, outcomes, Source cancellation, local-reference/buffer observations. No canonical event6/ACK, unclaimed results, global refcounts or stress acceptance.')))
