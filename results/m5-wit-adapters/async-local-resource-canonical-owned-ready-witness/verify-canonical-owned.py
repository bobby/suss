from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
summaries=re.findall(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out',log);assert len(summaries)==1
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and len(a['artifacts'])==5 and len(a['observer_prefixes'])==1
rows=re.findall(r'^local-canonical-owned-case observed=(false|true) distinct=(false|true) mode=([0-3]) real-event6=true Source-state-identity=true borrowed-backing-physical-identity=true owning-payload-drained-before-caller-dispose=true Source-destructors=2 imported-physical-drops=4 imported-canonical-drops=([34]) Ready-unclaimed-owning=(false|true) pending-GC=2 return-GC=1 live=0$',log,re.M)
assert len(rows)==16 and {tuple(v[:3])for v in rows}=={(o,d,str(m))for o in ['false','true']for d in ['false','true']for m in range(4)}
for observed,distinct,mode,canonical,ready in rows:assert int(canonical)==(4 if int(mode)>=2 else 3) and ready==('true'if mode=='3'else'false')
summary=re.findall(r'^local-canonical-owned observed=(false|true) cases=8 modes=4 Ready-unclaimed-owning-cases=2 real-canonical-event6=true awaited-cleanup-before-ACK=true caller-Source-destruction-before-ACK=true sibling-Pending-at-ACK=true Source-destructors=16 imported-physical-drops=32 imported-canonical-drops=28 native-IO=22 live=0$',log,re.M);assert summary==['false','true']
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
template=gzip.decompress((p/'local-canonical-owned-template.wasm.gz').read_bytes());original_sections=sections(template)
fixture=p/'executed-source/crates/suss-compile/tests/fixtures/canonical_local_owned_event6_export_pair'
wat=fixture.with_suffix('.wat').read_text();assert template==fixture.with_suffix('.wasm').read_bytes()
assert sum(kind==1 for kind,payload in original_sections)==2 and sum(kind==4 for kind,payload in original_sections)==1
for observed in ['false','true']:
 source=gzip.decompress((p/f'local-canonical-owned-source-observed-{observed}.wasm.gz').read_bytes());caller=gzip.decompress((p/f'local-canonical-owned-caller-observed-{observed}.wasm.gz').read_bytes());outer=sections(caller)
 assert [payload for kind,payload in outer if kind==4]==[source]
 assert [(kind,payload)for kind,payload in outer if kind!=4]==[(kind,payload)for kind,payload in original_sections if kind!=4]
assert log.count('local-canonical-owned-composition exact-Source=true exact-caller-core-modules=2 original-noncomponent-sections-preserved=true')==2
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_canonical_owned.rs').read_text();program=re.search(r'const SOURCE: &str = r#"(.*?)"#;',source,re.S)[1];schema=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-canonical-owned imported-types=1 local-types=1 complete-mappings=true async-methods=3 compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(schema.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['(if (i32.ne (local.get $status) (i32.const 4)) (then unreachable))','(if (i32.eqz (call $expired (i32.const 1))) (then unreachable))','(if (call $expired (i32.const 2)) (then unreachable))','(call $before-dispose (call $read (global.get $owner-a)) (call $read (global.get $owner-b)))','(call $drop-owner (global.get $owner-a))\n     (call $ack)']:
 assert compact(text)in compact(wat),text
for text in ['drop(store);','s.source_drops==[u64::MAX]','s.live.get(&a.0)==Some(&(a.1,a.2))','s.live.get(&b.0)==Some(&(b.1,b.2))','!s.live.contains_key(&donor)','s.canonical_drops==if s.mode>=2{vec![donor]}else{vec![]}','t.returned==[1]&&t.io_drops==[1]&&t.live.len()==4','assert_eq!(t.backing_drops,[da.0,a.0,db.0,b.0])','s.returned.contains(&301)&&s.io_drops.contains(&301)','assert_eq!(f.params.len(),3)']:
 assert compact(text)in compact(source),text
for text in ['(identical? before (suss.resource/state view))','(await (suss.async/completion))','(await (suss.resource/await-borrows backing))','(suss.resource/close! (:owner state))','(== (suss.internal.async/status @unclaimed) 1)','(host/ready-owned-witness)']:
 assert text in program,text
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=int(summaries[0]),fixed_cases=16,modes=4,actual_Ready_unclaimed_owning_cases=4,caller_canonical_Source_destructors=32,imported_physical_drops=64,imported_canonical_drops=56,Native_IO=44,explicit_post_Pending_GC=32,return_GC=16,artifacts=5,Source_exact_prefixes=1,exact_Source_compositions=2,exact_caller_core_modules_per_composition=2,Source_WIT_profiles_reconstructed=1,template_sha256=hashlib.sha256(template).hexdigest(),WAT_sha256=hashlib.sha256(wat.encode()).hexdigest(),qualification='Actual canonical subtask.cancel/status4/ACK of borrowed Source-local callers with nested borrowed imported receivers and owning donors/results. Native physical identity and Source map identity survive Pending/GC/cleanup. Ready-unclaimed owning payloads dispose before local scope retirement/caller disposal/ACK, preserving the sibling. Pending native Box teardown is distinct from canonical result disposal and Source local destruction. Fixed matrix only; no independent SDK/genuine stress/invalid-input/native-VM/full-workspace/issue/review acceptance inferred; counters do not measure heaps/RSS.')
(p/'canonical-owned-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
