from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete']and r['exit_code']==0 and r['head_unchanged']and not r['changed_inputs']
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out' in log
passed=re.findall(r'^error-context-SDK-control mode=(\d) scopes=16 decoded-messages=true Unicode-NUL-empty=true same-Store-identity-unassessed=true global-refcounts-unassessed=true Suss-runtime-cases=0$',log,re.M)
failed=re.findall(r'^error-context-SDK-control mode=(\d) scope=0 whole-Store-consumed-before-Native-only-error=true phase=runtime error=',log,re.M)
assert passed==['0','2']and failed==['1','3','4']
assert log.count('unknown handle index 1')==3 and 'error-context-SDK-characterization supported-modes=[0, 2] unsupported-modes=[1, 3, 4] unsupported-counted-as-interoperability-success=false Suss-runtime-cases=0' in log
base=p/'executed-source/tests/fixtures/wit-error-context-controls';m=json.loads((base/'manifest.json').read_text())
assert len(m['source_hashes'])==13
for name,digest in m['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==digest
for role in ['provider','consumer']:
 data=(base/(role+'.wasm')).read_bytes();assert len(data)==m['artifacts'][role]['component_bytes']and hashlib.sha256(data).hexdigest()==m['artifacts'][role]['component_sha256']
row,=a['artifacts'];assert row['name']=='sdk-control-composed.wasm'
blob=gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())
def leb(data,at):
 value=shift=0
 while True:
  byte=data[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35
at=8;nested=[]
while at<len(blob):
 section=blob[at];size,start=leb(blob,at+1);end=start+size;assert end<=len(blob)
 if section==4:nested.append(blob[start:end])
 at=end
assert nested==[(base/'provider.wasm').read_bytes(),(base/'consumer.wasm').read_bytes()]
source=(p/'executed-source/crates/suss-compile/tests/support/error_context_sdk_control.rs').read_text()
compact=lambda s:re.sub(r'\s+','',s)
for text in ['for mode in 0..5u32','for scope in 0..16u32','drop(store);','error-context-SDK-control mode={mode} scope={scope} whole-Store-consumed-before-Native-only-error=true','.wasm_component_model_implements(true)','assert_eq!(nested,[provider,consumer])']:
 assert compact(text)in compact(source),text
proof=dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),actual_characterization_test_passed=1,actual_characterization_test_failed=0,filtered=1,positive_SDK_modes=[0,2],positive_scopes_per_mode=16,unsupported_runtime_modes=[1,3,4],unsupported_first_scope=0,exact_error='unknown handle index 1',consumed_failed_Stores_before_Native_only_errors=3,exact_nested_SDK_components=2,SDK_source_hashes=13,composition_bytes=len(blob),composition_sha256=hashlib.sha256(blob).hexdigest(),Suss_runtime_cases=0,qualification='The characterization test passes by asserting the exact pinned limitations and rejecting unknown failure or unexpected pass. Unsupported modes remain negative and do not count as passing interoperability. Actual mixed SDK-only result: retained incoming copies and async construction succeed; synchronous construction and sync/async relay fail. Failed modes remain failed and are excluded from passing interoperability acceptance. Global context refcounts/identity/destructor counts, Source adapters, varied stress and complete workspace are unassessed.')
(p/'sdk-characterization-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
