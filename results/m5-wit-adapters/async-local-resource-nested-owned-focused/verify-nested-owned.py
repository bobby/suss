from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
summary=re.findall(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out',log);assert len(summary)==1
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
args=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES=')]
if args:assert args==['SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_NESTED_OWN_SCOPES']for i in range(len(r['command'])-1));o=json.loads((p/'live-default-process-observation.json').read_text());assert o['head']==r['head']and o['live_process']['scope_overrides']=={}and o['live_process']['cgroup']==r['cgroup'];assert o['live_process']['argv'][1:]==['lifetimes::nested_owned::','--test-threads=2','--nocapture'];n=10000;genuine=True
rows=re.findall(r'^local-nested-own observed=(false|true) scopes=(\d+) pairs=(\d+) Source-caller-destructors=(\d+) native-IO=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) callee-disposals=0 nested-owning-param-result=true Source-move-aliases-expired=true one-selected-local-type=true drivers=(\d+) live=0$',log,re.M);assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
for observed,*v in rows:assert list(map(int,v))==[n,n,2*n,2*n,2*n,2*n,n,1 if observed=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_nested_owned.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-nested-own local-defining-interface=true actual-nested-own-param-result=true complete-exports=true compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['drop(store);','returned.check(values[first],scope)?','returned.check(values[last],scope)?','self.wide==expected.wide&&self.label==expected.label&&self.parts==expected.parts','returned.resource_drop_concurrent(accessor).await?','let first=scope%2','assert_eq!(s.destructors,[values[first],values[last]])','assert_eq!(param,result)','wit_parser::TypeDefKind::Option(wit_parser::Type::Id(handle))']:
 assert compact(text)in compact(source),text
assert 'record packet {owner:option<own<counter>>,wide:u64,label:string,parts:list<tuple<u64,string>>}'in wit
assert '(identical? before (suss.resource/state owner))'in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=int(summary[0]),genuine_defaults=genuine,scopes_per_variant=n,variants=2,pairs=2*n,caller_canonical_Source_destructors=4*n,Native_IO=4*n,wait_entry_GC=4*n,actual_post_Pending_GC=4*n,return_GC=2*n,artifacts=2,exact_prefixes=1,Source_WIT_profiles_reconstructed=1,qualification='Actual Source-local owning resource round trips nested in record/option alongside independently decoded wide/Unicode/NUL/list/tuple data. Both completion orders, actual Source map identity, moved aliases, exact ownership/nominality, real caller destruction with a Pending sibling and bounded observations execute. Focus/default scope follows actual receipt. No SDK-owning/invalid-input/allocator/cancellation/native-VM/full-workspace/issue/review acceptance inferred; counters do not measure heaps/RSS.')
(p/'nested-owned-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
