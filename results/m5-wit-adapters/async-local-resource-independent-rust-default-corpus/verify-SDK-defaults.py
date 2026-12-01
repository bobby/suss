from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert r['exit_code']==0
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 10 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==9 and len(a['observer_prefixes'])==2
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert not any(v.startswith('SUSS_ASYNC_LOCAL_RUST_SCOPES=') for v in r['command'])
assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_RUST_SCOPES'] for i in range(len(r['command'])-1))
obs=json.loads((p/'live-default-process-observation.json').read_text())
assert obs['head']==r['head'] and obs['live_process']['scope_overrides']=={} and obs['live_process']['cgroup']==r['cgroup']
assert obs['live_process']['argv'][1:]==['lifetimes::generated_rust::','--test-threads=2','--nocapture']
n=10000
base=p/'executed-source/tests/fixtures/wit-async-local-rust';m=json.loads((base/'manifest.json').read_text())
for name,sha in m['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==sha
consumer=gzip.decompress((p/'local-Rust-consumer.wasm.gz').read_bytes());assert len(consumer)==m['consumer']['component_bytes']and hashlib.sha256(consumer).hexdigest()==m['consumer']['component_sha256']
for pending in ['false','true']:
 for observed in ['false','true']:
  stem=f'local-Rust-pending-{pending}-observed-{observed}';source=gzip.decompress((p/(stem+'.wasm.gz')).read_bytes());outer=gzip.decompress((p/(stem+'-composed.wasm.gz')).read_bytes());assert outer.count(source)==outer.count(consumer)==1
  original=gzip.decompress((p/(f'local-Rust-pending-{pending}-observed-false.wasm.gz')).read_bytes());assert source.startswith(original)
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
rows=re.findall(r'^local-Rust pending-io=(false|true) observed=(false|true) static=(false|true) scopes=(\d+) pairs=(\d+) caller-Source-destructors=(\d+) native-IO=(\d+) Source-completions=(\d+) wait-entry-GC=(\d+) actual-post-Pending-GC=(\d+) destructor-GC=(\d+) return-GC=(\d+) borrowed-leaves=(\d+) drivers=(\d+) live=0$',log,re.M)
assert len(rows)==8 and {tuple(v[:3])for v in rows}=={(i,o,s)for i in ['false','true']for o in ['false','true']for s in ['false','true']}
for io,obs,static,*fields in rows:
 leaves=lambda s:1+(s%5+1)//2+int(s%2==0)+int(static=='false')
 count=sum(leaves(s)+leaves(s+1)for s in range(n))
 assert list(map(int,fields))==[n,n,2*n,2*n if io=='true'else 0,0 if io=='true'else 2*n,2*n if io=='true'else 0,2*n,2*n,n,count,2 if obs=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_rust.rs').read_text();compact=lambda s:re.sub(r'\s+','',s)
for text in ['drop(store);','cx.gc(None)?','native.returned == [first]','gate.accepted == drops','assert_eq!(nested, [source, consumer])','Source-defined-resource=true']:assert compact(text)in compact(source),text
fixture=(base/'consumer/src/lib.rs').read_text()
for text in ['drop(a_owner);','drop(b_owner);','expired(10, counts[0])','expired(20, counts[1])','active(20, values[1]','active(10, values[0]','assert!(b.as_mut().poll(cx).is_pending())','assert!(a.as_mut().poll(cx).is_pending())']:assert compact(text)in compact(fixture),text
prefix=(base/'api.wit').read_text().split('world rust-consumer')[0];program=(base/'source.sus.template').read_text()
aot=re.findall(r'^public-file-aot local-Rust pending-io=(false|true) Source-defined-resource=true upstream-method-static=true complete-imports=\[.*?\] complete-exports=9 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert len(aot)==2
for io,compiler,source_hash,wit_hash in aot:
 schema=prefix+'\nworld api {import dropped:func(value:u64);import read-probe:func(value:u64);'+('import wait:async func(ticket:u32)->bool;'if io=='true'else'')+'export service:counters;}'
 pause='(await (host/wait ticket))'if io=='true'else'(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw "local Rust completion changed first outcome")))'
 assert hashlib.sha256(schema.encode()).hexdigest()==wit_hash and hashlib.sha256(program.replace('PAUSE_BODY',pause).encode()).hexdigest()==source_hash and compiler==a['compiler'][0]
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=10,genuine_default_scopes_per_variant=n,variants=8,pairs=8*n,caller_canonical_Source_destructors=16*n,native_IO=8*n,Source_completions=8*n,wait_entry_GC=8*n,actual_post_Pending_GC=16*n,Source_destructor_GC=16*n,return_GC=8*n,borrowed_leaves=sum(int(v[-2])for v in rows),Source_profiles_reconstructed=2,SDK_source_hashes=len(m['source_hashes']),artifacts=9,Source_exact_prefixes=2,exact_two_component_compositions=4,Rust_resource_provider=False,qualification='Genuine default independently generated Rust caller of real Source-defined local constructors/getters/async receiver methods and statics. Recursive local borrow lifetimes, exact wide/Unicode/NUL/report/errors, real caller Drop with a Pending sibling, Source map identity and private bounded observations execute with NativePending or zero-async Source completions. This does not establish owning SDK transfer, cancellation/fault/input matrices or full workspace/issue/review acceptance. Each of eight variants runs 10000 independently decoded overlapping pairs without inherited scope overrides.')
(p/'SDK-default-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
