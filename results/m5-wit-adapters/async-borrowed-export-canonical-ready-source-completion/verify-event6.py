#!/usr/bin/env python3
from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 56 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(a['artifacts'])==5 and len(a['observer_prefixes'])==1
blobs={v['name']:gzip.decompress((p/(v['name']+'.wasm.gz')).read_bytes())for v in a['artifacts']}
assert 'borrowed-async=2 upstream-kind=true' in log
rows=re.findall(r'incoming-borrow-event6 observed=(false|true) cases=8 modes=4 Ready-unclaimed-cases=2 actual-Source-Ready-status=true same-and-distinct=true real-canonical-event6=true awaited-cleanup-before-ACK=true sibling-Pending-at-ACK=true exact-physical-wide-values=true caller-owns-backing=true before-caller-dispose-live=true target-expired-before-native=true checked-Pending-GC=16 checked-return-GC=8 backing-drops=16 IO-drops=22 native-slots<=2',log)
assert sorted(rows)==['false','true']
def u32(b,at):
 value=0;shift=0
 while True:
  byte=b[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35

def leb(value):
 out=bytearray()
 while True:
  byte=value&127;value>>=7;out.append(byte|(128 if value else 0))
  if not value:return bytes(out)

def sections(b):
 assert b[:4]==b'\0asm';at=8;parts=[]
 while at<len(b):
  key=b[at];size,at=u32(b,at+1);parts.append((key,b[at:at+size]));at+=size
 assert at==len(b);return parts

def bodies(code):
 count,at=u32(code,0);result=[]
 for _ in range(count):
  size,at=u32(code,at);result.append(code[at:at+size]);at+=size
 assert at==len(code);return result


template=blobs['incoming-borrow-event6-template'];assert len([d for k,d in sections(template)if k==1])==2
compositions=[]
for o in ['false','true']:
 source=blobs['incoming-borrow-event6-source-observed-'+o];caller=blobs['incoming-borrow-event6-caller-observed-'+o]
 assert caller.count(source)==1 and [d for k,d in sections(caller)if k==1]==[d for k,d in sections(template)if k==1]
 assert [(k,d)for k,d in sections(caller)if k!=4]==[(k,d)for k,d in sections(template)if k!=4]
 assert [d for k,d in sections(caller)if k==4]==[source]
 compositions.append(dict(observed=o,exact_source_embedded_once=True,all_non_component_sections_and_both_new_caller_cores_retained=True,source_sha256=hashlib.sha256(source).hexdigest(),caller_sha256=hashlib.sha256(caller).hexdigest()))
enc=json.loads((p/'encoding-encoded-template.json').read_text());er=json.loads(gzip.decompress((p/'encoding-command.json.gz').read_bytes()));assert er['exit_code']==0 and er['complete']and not er['changed_inputs']and er['head_unchanged']
assert hashlib.sha256(gzip.decompress((p/'encoding-command.log.gz').read_bytes())).hexdigest()==er['log_sha256']
assert gzip.decompress((p/'encoding-encoded-template.wasm.gz').read_bytes())==template
wat=(p/'executed-source/crates/suss-compile/tests/fixtures/canonical_incoming_borrow_event6_export_pair.wat').read_bytes();assert hashlib.sha256(wat).hexdigest()==enc['wat_sha256'] and hashlib.sha256(template).hexdigest()==enc['wasm_sha256']
assert hashlib.sha256((p/'encoding-wat-parse.rs').read_bytes()).hexdigest()==enc['parser_source_sha256']
assert json.loads((p/'encoding-parser-build.json').read_text())['binary_sha256']==enc['parser_binary_sha256']
text=wat.decode();assert text.count('(call $drop-owner ')==2 and text.count('(call $before-dispose)')==1
order=['(if (i32.ne (local.get $status) (i32.const 4))','(call $before-dispose)','(call $drop-owner (global.get $owner-a))','(call $ack)','(call $drop-task (global.get $a))'];positions=[text.index(v)for v in order];assert positions==sorted(positions)
assert '(core func $drop-owner (canon resource.drop $counter))'in text
s=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_event6.rs').read_text();compact=lambda v:re.sub(r'\s+','',v)
for fragment in ['s.live.len()==2&&s.canonical_drops.is_empty()&&s.backing_drops.is_empty()','s.io_drops.contains(&301)&&s.returned.contains(&301)','*before_dispose.lock().unwrap()=false','*before_dispose.lock().unwrap()','Err("expired".into())','drop(store);','assert_eq!([s.starts[&1],s.starts[&2]],expected)','(suss.internal.async/status @unclaimed) 1','(await (suss.async/completion))','Ready/unclaimed target was not actually ready with live caller ownership']:
 assert compact(fragment)in compact(s),fragment
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),canonical_event6_cases=16,modes=4,actual_Source_Ready_unclaimed_cases=4,caller_physical_disposals=32,native_IO=44,checked_Pending_GC=32,checked_return_GC=16,artifacts=5,observer_prefixes=1,exact_compositions=compositions,qualification='Actual incoming async borrowed scopes through real canonical subtask.cancel/status4/ACK. Caller owns two native resources, witnesses both alive after callee cancellation/loan cleanup and explicitly drops target before ACK; sibling stays Pending. Saved target views reject before native access by ACK and all Source/native/driver bounds retire. New caller modules deliberately add own parameters/resource drops; they are conserved relative to this new template, not byte-identical to older owner-backed fixtures. Fixed16cases include4actual Source-Ready/unclaimed cancellations and are not10,000stress or native/VM faults, independent Rust or full workspace/issue/review acceptance.')
(p/'event6-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='exact_compositions'}))
