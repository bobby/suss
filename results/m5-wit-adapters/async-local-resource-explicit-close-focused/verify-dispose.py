from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert r['complete']and r['exit_code']==0 and r['head_unchanged']and not r['changed_inputs']
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 10 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
args=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_DISPOSE_SCOPES=')]
if args:assert args==['SUSS_ASYNC_LOCAL_DISPOSE_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_DISPOSE_SCOPES']for i in range(len(r['command'])-1));obs=json.loads((p/'live-default-process-observation.json').read_text());assert obs['head']==r['head']and obs['live_process']['scope_overrides']=={}and obs['live_process']['cgroup']==r['cgroup'];assert obs['live_process']['argv'][1:]==['lifetimes::dispose::','--test-threads=2','--nocapture'];n=10000;genuine=True
rows=re.findall(r'^local-explicit-dispose observed=(false|true) scopes=(\d+) pairs=(\d+) Source-explicit-destructors=(\d+) native-IO=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) Source-closes-per-pair=2 caller-returned-owner-destructors=0 normal-typed-caught=true Source-close-aliases-expired=true one-selected-local-type=true drivers=(\d+) live=0$',log,re.M);assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
for observed,*values in rows:assert list(map(int,values))==[n,n,2*n,2*n,2*n,2*n,n,1 if observed=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_dispose.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-explicit-dispose complete-exports=4 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
assert '(suss.resource/close! owner)'in program and '(identical? before (suss.resource/state owner))'in program
assert '.resource_drop'not in source
for text in ['drop(store);','let mode = (scope % 3) as u32','let first = scope % 2','returned == expected(values[first])','returned == expected(values[last])']:
 assert compact(text)in compact(source),text
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=10,genuine_defaults=genuine,scopes_per_variant=n,variants=2,pairs=2*n,Source_explicit_destructors=4*n,Native_caller_destructors=0,Native_IO=4*n,wait_entry_GC=4*n,actual_post_Pending_GC=4*n,return_GC=2*n,normal_cases=2*sum(i%3==0 for i in range(n)),typed_error_cases=2*sum(i%3==1 for i in range(n)),caught_error_cases=2*sum(i%3==2 for i in range(n)),artifacts=2,exact_prefixes=1,Source_WIT_profiles_reconstructed=1,qualification='Actual Source finally explicitly closes transferred local owning parameters after externally released Pending I/O for normal/typed/caught outcomes. Both completion orders, exact wide data/Source map identity, closed-alias expiration before Native probe and first Source destruction with a Pending sibling execute. Caller never reuses/disposes handed-off handles. Source-triggered destruction is distinct from caller canonical destruction. Focused/default scope follows actual receipt; this does not certify cancellation/Ready-owning/SDK/input/native-VM/full-workspace/issue/review gates; bounded observations do not measure heaps/RSS.')
(p/'dispose-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
