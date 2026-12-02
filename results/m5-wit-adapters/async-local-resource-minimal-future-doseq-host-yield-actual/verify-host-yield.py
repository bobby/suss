from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();old=p.parent/'async-local-resource-minimal-future-doseq-status';b=json.loads(gzip.decompress((old/'command.json.gz').read_bytes()));before=gzip.decompress((old/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and b['exit_code']==101
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out'in log
assert 'Source-future-status=0'in before and 'reads: [11, 22]'in before
for pattern in [r'source-sha256=([a-f0-9]{64})',r'wit-sha256=([a-f0-9]{64})',r'compiler-source-sha256=([a-f0-9]{64})']:assert re.findall(pattern,log)==re.findall(pattern,before)
prod={k:v for k,v in r['inputs'].items()if k.startswith('crates/suss-compile/src/')and k.endswith('.rs')};assert len(prod)==231 and all(b['inputs'][k]==v for k,v in prod.items())
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_future_loops.rs').read_text();assert 'yield_to_store().await;'in source and 'assert_eq!(trace.lock().unwrap().reads,[11,22,99]);'in re.sub(r'\s+','',source)
helper=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_lifetimes.rs').read_text();assert 'async fn yield_to_store()'in helper and 'cx.waker().wake_by_ref();'in helper and 'Poll::Pending'in helper
print(json.dumps(dict(actual_pass=True,Source_WIT_compiler_equal_failed_status_control=True,Native_trace=[11,22,99],Source_result=7,qualification='Test-only host scheduling repair; separate artifact hashes are not asserted equal. No Source compiler or local-resource acceptance inferred.')))
