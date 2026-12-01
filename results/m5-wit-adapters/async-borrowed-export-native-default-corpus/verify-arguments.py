#!/usr/bin/env python3
"""Check raw incoming argument rows and reconstruct both allocator instruments."""
from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
out=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(out/'verify.py')],check=True)
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));a=json.loads((out/'artifact-identities.json').read_text());log=gzip.decompress((out/'command.log.gz').read_bytes()).decode()

def selected(name):return name.startswith('incoming-borrow-arguments-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==4 and len(a['observer_prefixes'])==1

assert r['exit_code']==0
assert 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
blobs={v['name']:gzip.decompress((out/(v['name']+'.wasm.gz')).read_bytes()) for v in a['artifacts']};assert len(blobs)==4 and len(a['observer_prefixes'])==1
assert 'selected-async-borrowed-exports=["remember", "run"]' in log
rows=re.findall(r'^incoming-arguments-allocation observed=(false|true) row=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+) caller-owned=true source-order=true expired-async-view=true$',log,re.M)
assert len(rows)==72
seen={}
for o,i,bad,canonical,frame in rows:
 key=o,int(i),bad
 assert key not in seen and int(canonical)>0 and frame=='2';seen[key]=int(canonical),int(frame)
assert set(seen)=={(o,i,bad)for o in ['false','true']for i in range(18)for bad in ['false','true']}
for (o,i,bad),value in seen.items():assert value==seen[o,i,'true' if bad=='false' else 'false']
summaries=re.findall(r'^incoming-arguments observed=(false|true) cases=18 paired-calls=36 backing-drops=180 io-drops=72 checked-Pending-GC=36 caller-only-disposal=true live=0$',log,re.M)
assert sorted(summaries)==['false','true']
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

def counter_changes(before_blob,after_blob,label):
 before,after=sections(before_blob),sections(after_blob);assert len(after)==len(before)+8 and [key for key,data in after[len(before):]]==[6,7,8,11]*2
 assert [key for key,data in before]==[key for key,data in after[:len(before)]]
 changed=[i for i,(a,b)in enumerate(zip(before,after))if a!=b];assert len(changed)==2 and all(before[i][0]==1 for i in changed)
 proof=[]
 for component in changed:
  old,new=sections(before[component][1]),sections(after[component][1]);assert len(old)==len(new)and [k for k,v in old]==[k for k,v in new]
  changed2=[i for i,(a,b)in enumerate(zip(old,new))if a!=b];assert {old[i][0]for i in changed2}=={1,3,6,7,10}
  appended={}
  for i in changed2:
   kind,a=old[i];_,b=new[i]
   if kind==10:continue
   an,at=u32(a,0);bn,bt=u32(b,0);assert bn==an+1 and b[bt:].startswith(a[at:]);appended[kind]=b[bt+len(a[at:]):]
  assert appended[1]==b'\x60\x00\x01\x7e'and appended[6]==b'\x7e\x01\x42\x00\x0b'
  code=next(i for i,(k,v)in enumerate(old)if k==10);a,b=bodies(old[code][1]),bodies(new[code][1]);assert len(b)==len(a)+1
  getter=b[-1];assert getter[:2]==b'\x00\x23';global_index,end=u32(getter,2);assert getter[end:]==b'\x0b';prefix=b'\x23'+leb(global_index)+b'\x42\x01\x7c\x24'+leb(global_index)
  changed3=[i for i,(x,y)in enumerate(zip(a,b))if x!=y];assert len(changed3)==1;function=changed3[0];x,y=a[function],b[function];assert len(y)==len(x)+len(prefix)
  offsets=[i for i in range(len(y))if y[i:i+len(prefix)]==prefix and y[:i]+y[i+len(prefix):]==x];assert offsets
  proof.append(dict(artifact=label,component_core_section=component,local_function=function,counter_global=global_index,insertion_offsets=offsets,original_instructions_and_all_other_sections_retained=True))
 return proof

patches=[]
for o in ['false','true']:
 stem='incoming-borrow-arguments-observed-'+o
 patches+=counter_changes(blobs[stem+'-production'],blobs[stem+'-executed'],stem)
assert len(patches)==4
source=(out/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_arguments.rs').read_text()
for required in ['row 11','12 @stale','14 moved','16 foreign','17 [:some foreign]','7 [:some owner]','[:taken :views :ticket]','delta,','control_delta.take().unwrap()','table.delete(caller)','drop(store);']:
 assert required in source,required
proof=dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),compiler=a['compiler'],invalid_rows=18,variants=2,paired_valid_invalid_calls=72,expired_remember_calls=72,valid_mixed_native_IO=144,caller_disposals=72,total_physical_backing_disposals=360,checked_Pending_GC=72,artifacts=4,observer_prefixes=1,allocator_instrument_proofs=patches,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(out/'arguments-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='allocator_instrument_proofs'}))
