from pathlib import Path
import gzip,json,re,subprocess,sys,hashlib
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert r['complete']and r['exit_code']==0 and not r['changed_inputs']and r['head_unchanged']
assert 'test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==21 and len(a['observer_prefixes'])==10
assert not any(re.match(r'SUSS_ASYNC_LOCAL(?:_RECURSIVE|_OWN)?_SCOPES=',v)for v in r['command'])
for name in ['SUSS_ASYNC_LOCAL_SCOPES','SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES','SUSS_ASYNC_LOCAL_OWN_SCOPES']:
 assert any(r['command'][i:i+2]==['-u',name]for i in range(len(r['command'])-1))
obs=json.loads((p/'live-default-process-observation.json').read_text());assert obs['head']==r['head']and obs['live_process']['scope_overrides']=={}and obs['live_process']['cgroup']==r['cgroup'];assert obs['live_process']['argv'][1:]==['lifetimes::','--skip','lifetimes::generated_rust::','--test-threads=2','--nocapture']
n=10000
for kind,tail in [('local-runtime','one-selected-local-type=true'),('local-own','owning-param-result=true Source-move-aliases-expired=true one-selected-local-type=true')]:
 pattern=rf'^{kind} observed=(false|true) scopes=(\d+) pairs=(\d+) Source-caller-destructors=(\d+) native-IO=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) callee-disposals=0 {re.escape(tail)} drivers=(\d+) live=0$'
 rows=re.findall(pattern,log,re.M);assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
 for observed,*values in rows:assert list(map(int,values))==[n,n,2*n,2*n,2*n,2*n,n,1 if observed=='true'else 0]
rows=re.findall(r'^local-recursive static=(false|true) canonical=(false|true) pending-io=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) Source-caller-destructors=(\d+) native-IO=(\d+) source-completions=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) callee-disposals=0 recursive-options-lists-result-tuple=true exact-Unicode-NUL=true normal-typed-caught=true one-selected-local-type=true drivers=(\d+) live=0$',log,re.M)
assert len(rows)==16 and {tuple(v[:4])for v in rows}=={(s,c,i,o)for s in ['false','true']for c in ['false','true']for i in ['false','true']for o in ['false','true']}
for static,canonical,pending,observed,*values in rows:assert list(map(int,values))==[n,n,2*n,2*n if pending=='true'else 0,0 if pending=='true'else 2*n,2*n if pending=='true'else 0,2*n,n,1 if observed=='true'else 0]
assert 'ordinary-future-doseq resource-declarations=0 Source-result=7 native-iterations=[11,22] actual-runtime=true'in log
# Reconstruct the actual selected Source and WIT inputs independently.
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_recursive.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];template=re.search(r'let api = format!\(\s*r#"(.*?)"#,',source,re.S)[1];declaration=json.loads(re.search(r'let declaration = ("[^\n]+")\s*;',source)[1])
profiles=re.findall(r'^public-file-aot local-recursive static=(false|true) canonical=(false|true) pending-io=(false|true) local-defining-interface=true complete-imports-mapped=true complete-exports=6 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert len(profiles)==8
for static,canonical,pending,compiler,source_hash,wit_hash in profiles:
 schema=template.format(declaration.replace('inspect:async','inspect:static async')if static=='true'else'', ''if static=='true'else declaration,'import wait:async func(ticket:u32)->bool;'if pending=='true'else'','counters'if canonical=='true'else'api:counters')
 pause='(await (host/wait ticket))'if pending=='true'else'(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw "local first completion changed")))'
 actual=program.replace('RESOURCE_CONTEXT','test:local-recursive/counters@1.0.0'if canonical=='true'else'api').replace('PAUSE_BODY',pause)
 assert hashlib.sha256(schema.encode()).hexdigest()==wit_hash and hashlib.sha256(actual.encode()).hexdigest()==source_hash and compiler==a['compiler'][0]
leaves=lambda s:1+(s%5+1)//2+int(s%2==0);per_variant=sum(leaves(s)+leaves(s+1)for s in range(n))
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=4,filtered=2,genuine_default_scopes_per_variant=n,stress_variants=20,pairs=20*n,caller_canonical_Source_destructors=40*n,native_IO=24*n,Source_completions=16*n,wait_callback_entry_GC=24*n,Source_destructor_callback_GC=40*n,actual_post_Pending_GC=40*n,return_GC=20*n,recursive_borrowed_leaves_per_variant=per_variant,total_recursive_borrowed_leaves=16*per_variant,fixed_ordinary_loop_cases=1,SDK_runtime_tests_selected=False,artifacts=21,exact_prefixes=10,Source_WIT_profiles_reconstructed=8,qualification='Actual complete Native local-resource module selection at genuine10000defaults, excluding the separate SDK test and validation-only AOT probe. Borrowed method,recursive static/freestanding/named/canonical/zero-async and scalar owning parameter/result variants execute; fixed ordinary loop confirms host callback scheduling. No cancellation/ACK,input/native-VM/SDK-default/full-workspace/issue/review acceptance inferred; bounded counters do not measure whole heaps/RSS.')
(p/'native-default-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
