from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
scope_args=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_CANCEL_SCOPES=')]
if scope_args:
 assert scope_args==['SUSS_ASYNC_LOCAL_CANCEL_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_CANCEL_SCOPES']for i in range(len(r['command'])-1))
 obs=json.loads((p/'live-default-process-observation.json').read_text());assert obs['head']==r['head'] and obs['live_process']['scope_overrides']=={} and obs['live_process']['cgroup']==r['cgroup'];assert obs['live_process']['argv'][1:]==['lifetimes::source_cancel::','--test-threads=2','--nocapture'];n=10000;genuine=True
rows=re.findall(r'^local-Source-cancel observed=(false|true) shape=([0-2]) scopes=(\d+) pairs=(\d+) caller-Source-destructors=(\d+) NativeIO=(\d+) awaited-cleanups=(\d+) explicit-post-Pending-GC=(\d+) return-GC=(\d+) drivers=(\d+) live=0$',log,re.M)
assert len(rows)==6 and {tuple(v[:2])for v in rows}=={(o,str(s))for o in ['false','true']for s in range(3)}
for observed,shape,*values in rows:
 cleanup=int(shape)!=0
 assert list(map(int,values))==[n,n,2*n,3*n if cleanup else 2*n,n if cleanup else 0,3*n if cleanup else 2*n,n,1 if observed=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_cancel.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-Source-cancel local-defining-interface=true upstream-implicit-receiver=true complete-exports=6 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['drop(store);','accepted && before == after && before == u32::from(entered)','!again && before == after','reply == Err("cancelled".into())','native.io_drops.contains(&ticket)','owners[target].resource_drop_concurrent(accessor).await?','owners[sibling].resource_drop_concurrent(accessor).await?','let target = scope % 2;','retained.call_concurrent(accessor, (other,)).await?.0 == Ok(values[sibling])']:
 assert compact(text)in compact(source),text
assert '(identical? before (suss.resource/state owner))'in program and '(when cleanup (await (host/wait (+ ticket 100))))'in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=6,genuine_defaults=genuine,scopes_per_variant=n,variants=6,pairs=6*n,caller_canonical_Source_destructors=12*n,Native_IO=16*n,awaited_cleanup_cases=4*n,explicit_post_Pending_GC=16*n,return_GC=6*n,artifacts=2,exact_prefixes=1,Source_WIT_profiles_reconstructed=1,qualification='Actual Source child cancellation of a local borrowed receiver: body-only, newly awaited cleanup and already-entered awaited cleanup, both target orders, original/observed. Views preserve Source map identity through cleanup, expire before Native read, and real caller destruction leaves a Pending sibling. No-inline/duplicate controls and bounded observations execute. This does not establish real canonical event6/ACK, Ready-owning cancellation, SDK defaults, invalid-input/Native-VM matrices, complete workspace or promotion/review acceptance; counters do not measure heaps/RSS.')
(p/'Source-cancel-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
