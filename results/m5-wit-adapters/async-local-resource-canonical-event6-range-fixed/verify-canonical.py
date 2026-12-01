from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and len(a['artifacts'])==5 and len(a['observer_prefixes'])==1
rows=re.findall(r'^local-canonical-event6 observed=(false|true) distinct=(false|true) mode=([0-3]) exact-caller-owner-values=true Source-state-identity=true caller-canonical-destructors=2 callee-disposals=0 target-saved-view-expired-before-Native-probe=true target-Caller-drop-before-ACK=true sibling-Pending-at-ACK=true pool-live=0 slots<=2$',log,re.M)
assert len(rows)==16 and set(rows)=={(o,d,str(m))for o in ['false','true']for d in ['false','true']for m in range(4)}
summary=re.findall(r'^local-canonical-event6 observed=(false|true) cases=8 modes=4 Source-Ready-unclaimed=2 actual-canonical-cancel=true awaited-cleanup-before-ACK=true caller-Source-destructors=16 NativeIO=22 checked-Pending-GC=16 checked-return-GC=8 drivers=(\d+) live=0$',log,re.M);assert summary==[('false','0'),('true','2')]
def sections(data):
 assert data[:8]==b'\0asm\r\0\1\0';at=8;out=[]
 while at<len(data):
  kind=data[at];at+=1;size=shift=0
  while True:
   byte=data[at];at+=1;size|=(byte&127)<<shift
   if byte<128:break
   shift+=7;assert shift<35
  payload=data[at:at+size];assert len(payload)==size;at+=size;out.append((kind,payload))
 assert at==len(data);return out
template=gzip.decompress((p/'local-canonical-event6-template.wasm.gz').read_bytes());original_sections=sections(template)
wat=(p/'executed-source/crates/suss-compile/tests/fixtures/canonical_local_resource_event6_export_pair.wat').read_text()
assert template==(p/'executed-source/crates/suss-compile/tests/fixtures/canonical_local_resource_event6_export_pair.wasm').read_bytes()
assert sum(kind==1 for kind,payload in original_sections)==2 and sum(kind==4 for kind,payload in original_sections)==1
for observed in ['false','true']:
 source=gzip.decompress((p/f'local-canonical-source-observed-{observed}.wasm.gz').read_bytes());caller=gzip.decompress((p/f'local-canonical-caller-observed-{observed}.wasm.gz').read_bytes());outer=sections(caller)
 assert [payload for kind,payload in outer if kind==4]==[source]
 assert [(kind,payload)for kind,payload in outer if kind!=4]==[(kind,payload)for kind,payload in original_sections if kind!=4]
assert log.count('local-canonical-composition exact-Source=true exact-caller-core-modules=2 original-noncomponent-sections-preserved=true')==2
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_event6.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];schema=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-canonical-event6 local-defining-interface=true upstream-methods=true complete-exports=7 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(schema.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['(if (i32.ne (local.get $status) (i32.const 4)) (then unreachable))','(if (i32.eqz (call $expired (i32.const 1))) (then unreachable))','(if (call $expired (i32.const 2)) (then unreachable))','(call $before-dispose (call $read (global.get $owner-a)) (call $read (global.get $owner-b)))','(call $drop-owner (global.get $owner-a))\n     (call $ack)']:
 assert compact(text)in compact(wat),text
for text in ['drop(store);','state.requested && state.before_dispose && !state.ack','native.destructors == [u64::MAX]','!native.returned.contains(&2)','native.returned.contains(&301) && native.io_drops.contains(&301)']:
 assert compact(text)in compact(source),text
assert '(identical? before (suss.resource/state owner))'in program and '(await (suss.async/completion))'in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=7,fixed_cases=16,modes=4,Source_Ready_unclaimed_ordinary_cases=4,caller_canonical_Source_destructors=32,Native_IO=44,explicit_post_Pending_GC=32,return_GC=16,artifacts=5,Source_exact_prefixes=1,exact_Source_compositions=2,exact_caller_core_modules_per_composition=2,Source_WIT_profiles_reconstructed=1,template_sha256=hashlib.sha256(template).hexdigest(),WAT_sha256=hashlib.sha256(wat.encode()).hexdigest(),qualification='Actual canonical subtask.cancel/status4/ACK for Source-defined caller owners, same/distinct exports, body/new/entered cleanup and ordinary Ready/unclaimed import. Saved target views expire before Native read and both caller-owned values remain readable before actual target canonical destruction/ACK, with a Pending sibling. Source state identity and bounded observations execute. This is a fixed native matrix, not owning-Ready/SDK/genuine stress/invalid-input/native-VM/full-workspace/issue/review acceptance; counters do not measure heaps/RSS.')
(p/'canonical-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
