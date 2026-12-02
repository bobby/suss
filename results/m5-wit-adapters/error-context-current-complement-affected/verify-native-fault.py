from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test native_fault::native_operation_failures_consume_context_store_without_source_recovery_or_cleanup ... ok' in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_native_fault.rs').read_text()
source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',helper,re.S)[1];wit=re.search(r'const WIT: &str = "(.*?)";',helper)[1]
for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
 assert (p/'public-aot-inputs'/('error-context-native-fault.'+suffix)).read_bytes()==data
 assert hashlib.sha256(data).hexdigest() in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-native-fault-')];assert len(rows)==2
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
assert blobs['error-context-native-fault-observed-true.wasm'].startswith(blobs['error-context-native-fault-observed-false.wasm'])
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
for observe in ['false','true']:
 for caught in ['false','true']:assert f'error-context-native-fault observed={observe} case=healthy source-caught={caught} Source-cleanups=2 actual-local-canonical-drop-calls=2 Pending-sibling-survives=true' in log
 assert f'error-context-native-fault observed={observe} case=Native-operation whole-Store-consumed-before-Native-only-trace=true both-IO-Pending=true source-catch=0 source-cleanup=0 guest-after-failure=0 Native-IO-RAII-drops=2' in log
failure=helper[helper.index('if fault {'):helper.index('} else {',helper.index('if fault {'))]
assert failure.index('drop(store);')<failure.index('let error')<failure.index('let t = trace.lock()')
proof=dict(head=r['head'],seconds=r['seconds'],healthy_Stores=4,failed_Native_Stores=2,exact_Source_observer_prefixes=1,artifacts=2,actual_Source_WIT_reconstructed=2,qualification='Actual Native operation faults consume whole Store before Native-only traces; ordinary Source catch/cleanup healthy controls remain separate. IO RAII disposal is not canonical context destruction. No VM/stress/unclaimed/full-workspace inference.')
(p/'native-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
