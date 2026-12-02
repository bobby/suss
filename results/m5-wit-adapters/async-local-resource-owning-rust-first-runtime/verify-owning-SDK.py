from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert r['exit_code']==0
summary=re.findall(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out',log);assert len(summary)==1
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==9 and len(a['observer_prefixes'])==2
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
args=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES=')]
if args:assert args==['SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_OWN_RUST_SCOPES']for i in range(len(r['command'])-1));obs=json.loads((p/'live-default-process-observation.json').read_text());assert obs['head']==r['head']and obs['live_process']['scope_overrides']=={}and obs['live_process']['cgroup']==r['cgroup'];assert obs['live_process']['argv'][1:]==['lifetimes::generated_owned_rust::','--test-threads=2','--nocapture'];n=10000;genuine=True
base=p/'executed-source/tests/fixtures/wit-async-local-owned-rust';m=json.loads((base/'manifest.json').read_text())
for name,sha in m['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==sha
consumer=gzip.decompress((p/'local-own-Rust-consumer.wasm.gz').read_bytes());assert len(consumer)==m['consumer']['component_bytes']and hashlib.sha256(consumer).hexdigest()==m['consumer']['component_sha256']
for pending in ['false','true']:
 for observed in ['false','true']:
  stem=f'local-own-Rust-pending-{pending}-observed-{observed}';source=gzip.decompress((p/(stem+'.wasm.gz')).read_bytes());outer=gzip.decompress((p/(stem+'-composed.wasm.gz')).read_bytes());assert outer.count(source)==outer.count(consumer)==1
  original=gzip.decompress((p/(f'local-own-Rust-pending-{pending}-observed-false.wasm.gz')).read_bytes());assert source.startswith(original)
  at=8;nested=[]
  while at<len(outer):
   kind=outer[at];at+=1;size=0;shift=0
   while True:
    byte=outer[at];at+=1;size|=(byte&127)<<shift
    if byte<128:break
    shift+=7;assert shift<35
   payload=outer[at:at+size];assert len(payload)==size;at+=size
   if kind==4:nested.append(payload)
  assert at==len(outer)and nested==[source,consumer]
assert log.count('exact-Source=true exact-consumer=true components=2 Rust-resource-provider=false')==4
rows=re.findall(r'^local-own-Rust pending-io=(false|true) observed=(false|true) static=(false|true) scopes=(\d+) pairs=(\d+) caller-Source-destructors=(\d+) native-IO=(\d+) Source-completions=(\d+) wait-entry-GC=(\d+) actual-post-Pending-GC=(\d+) destructor-GC=(\d+) return-GC=(\d+) owning-param-result=true moved-handles-never-reused=true drivers=(\d+) live=0$',log,re.M)
assert len(rows)==8 and {tuple(v[:3])for v in rows}=={(i,o,s)for i in ['false','true']for o in ['false','true']for s in ['false','true']}
for io,obs,static,*fields in rows:
 assert list(map(int,fields))==[n,n,2*n,2*n if io=='true'else 0,0 if io=='true'else 2*n,2*n if io=='true'else 0,2*n,2*n,n,2 if obs=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_owned_rust.rs').read_text();compact=lambda s:re.sub(r'\s+','',s)
for text in ['drop(store);','cx.gc(None)?','native.returned == [first]','gate.accepted == drops','assert_eq!(nested, [source, consumer])','Source-defined-resource=true']:assert compact(text)in compact(source),text
fixture=(base/'consumer/src/lib.rs').read_text()
for text in ['packet(a_owner,scope,values[0],&labels[0])','packet(b_owner,scope+1,values[1],&labels[1])','assert_eq!(packet.parts,parts(scope,value,label))','assert_eq!(owner.identity(),id)','drop(owner);','expired(10)','expired(20)','active(20, values[1]','active(10, values[0]','assert!(b.as_mut().poll(cx).is_pending())','assert!(a.as_mut().poll(cx).is_pending())']:assert compact(text)in compact(fixture),text
assert fixture.count('drop(owner);')==4

prefix=(base/'api.wit').read_text().split('world rust-consumer')[0];program=(base/'source.sus.template').read_text()
aot=re.findall(r'^public-file-aot local-own-Rust pending-io=(false|true) Source-defined-resource=true upstream-free-static-own=true complete-imports=\[.*?\] complete-exports=9 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert len(aot)==2
for io,compiler,source_hash,wit_hash in aot:
 schema=prefix+'\nworld api {import dropped:func(value:u64);import read-probe:func(value:u64);'+('import wait:async func(ticket:u32)->bool;'if io=='true'else'')+'export service:counters;}'
 pause='(await (host/wait ticket))'if io=='true'else'(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw "local Rust completion changed first outcome")))'
 assert hashlib.sha256(schema.encode()).hexdigest()==wit_hash and hashlib.sha256(program.replace('PAUSE_BODY',pause).encode()).hexdigest()==source_hash and compiler==a['compiler'][0]
assert '(identical? before (suss.resource/state owner))'in program and '(suss.resource/create "service#counter"'in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=int(summary[0]),genuine_defaults=genuine,scopes_per_variant=n,variants=8,pairs=8*n,owning_input_transfers=16*n,owning_return_transfers=16*n,caller_canonical_Source_destructors=16*n,callee_disposals=0,native_IO=8*n,Source_completions=8*n,wait_entry_GC=8*n,actual_post_Pending_GC=16*n,Source_destructor_GC=16*n,return_GC=8*n,Source_profiles_reconstructed=2,SDK_source_hashes=len(m['source_hashes']),artifacts=9,Source_exact_prefixes=2,exact_two_component_compositions=4,Rust_resource_provider=False,qualification='Actual independent pinned Rust caller moves nested record/option owning local resources through free/static async Source exports. Rust consumes the input wrappers and independently decodes returned identity, wide/Unicode/NUL/list/tuple fields. Source map identity survives real Pending Native I/O or zero-selected-async-import Source completions, old Source owning aliases expire after canonical return, and real Rust Drop of the first returned resource preserves its Pending sibling. All observations retire within asserted bounds. Focus/default scopes follow actual receipt; this does not certify defaults from an explicit16 override or other cancellation/fault/input/full-workspace/issue/review gates. Source-defined resources are not replaced by Rust providers; whole heaps/RSS unmeasured.')
(p/'owning-SDK-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
