from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();a=json.loads((p/'artifact-identities.json').read_text())
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
rows=re.findall(r'^typed-future-SDK-control mode=(\d+) independently-decoded-scopes=16 write-Pending-observations=(\d+) read-Pending-observations=(\d+) explicit-fallback-invocations=(\d+) Suss-components=0 public-Suss-future-acceptance=false global-endpoint-counts-unassessed=true$',log,re.M);assert len(rows)==6 and {int(row[0])for row in rows}==set(range(6))
for mode,writes,reads,defaults in map(lambda row:tuple(map(int,row)),rows):
 assert defaults==(16 if mode==1 else 0)
 if mode==4:assert writes>=16
 if mode==5:assert reads>=16
assert 'typed-future-SDK-control modes=6 independently-decoded-scopes=96 source-components=0 not-public-Suss-acceptance=true' in log
base=p/'executed-source/tests/fixtures/wit-future-controls';manifest=json.loads((base/'manifest.json').read_text())
for name,digest in manifest['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==digest
assert manifest['generator']=='unmodified wit-bindgen=0.61.1; locked standard wit-component'
for suffix,key in [('core.wasm','core'),('wasm','component')]:
 data=(base/('control.'+suffix)).read_bytes();row=manifest['artifacts']['control'];assert len(data)==row[key+'_bytes']and hashlib.sha256(data).hexdigest()==row[key+'_sha256']
source=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_future_sdk_control.rs').read_text();assert 'u64::MAX - u64::from(scope)' in source and 'u64::MAX - 31' in source and 'drop(store)' in source and 'result.fallbacks' in source
proof=dict(head=r['head'],seconds=r['seconds'],passed=1,failed=0,filtered=0,actual_modes=6,independently_decoded_scopes=96,SDK_source_hashes=len(manifest['source_hashes']),unmodified_SDK=True,Suss_components=0,public_Suss_typed_endpoint_cases=0,modes=[dict(zip(['mode','write_Pending_observations','read_Pending_observations','explicit_fallback_invocations'],map(int,row)))for row in rows],qualification='Actual Source-free pinned SDK/Native lifecycle control: exact wide payloads, explicit fallback completion, closed reader and cancellation/retry before or after actual Pending. No Source endpoint transport, global endpoint counts, physical destruction, stress or whole issue acceptance is inferred.')
(p/'sdk-runtime-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
