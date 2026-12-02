#!/usr/bin/env python3
"""Check raw incoming argument rows and reconstruct both allocator instruments."""
from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
out=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(out/'verify.py')],check=True)
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));a=json.loads((out/'artifact-identities.json').read_text());log=gzip.decompress((out/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0
assert 'test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
blobs={v['name']:gzip.decompress((out/(v['name']+'.wasm.gz')).read_bytes()) for v in a['artifacts']};assert len(blobs)==22 and len(a['observer_prefixes'])==7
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
for stem in ['incoming-borrow-arguments-observed-'+o for o in ['false','true']]+['borrowed-arguments-counted-true-canonical-'+c+'-observed-'+o for c in ['false','true']for o in ['false','true']]+['borrowed-nominal-counted-true-observed-'+o for o in ['false','true']]:
 patches+=counter_changes(blobs[stem+'-production'],blobs[stem+'-executed'],stem)
assert len(patches)==16
oldrows=re.findall(r'^borrowed-arguments-allocation canonical=(false|true) observed=(false|true) row=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+)',log,re.M)
assert len(oldrows)==96
seen={}
for c,o,i,bad,alloc,frame in oldrows:
 key=c,o,int(i),bad;assert key not in seen and int(alloc)>0 and frame=='1';seen[key]=int(alloc),int(frame)
assert set(seen)=={(c,o,i,bad)for c in ['false','true']for o in ['false','true']for i in range(12)for bad in ['false','true']}
for key,value in seen.items():assert value==seen[key[:-1]+('true'if key[-1]=='false'else'false',)]
oldsum=re.findall(r'^borrowed-arguments counted=(false|true) canonical=(false|true) observed=(false|true) cases=12 pairs=12 calls=24 backing-drops=72 io-drops=24',log,re.M)
assert len(oldsum)==8 and set(oldsum)=={(t,c,o)for t in ['false','true']for c in ['false','true']for o in ['false','true']}
nominal=re.findall(r'^borrowed-nominal counted=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) calls=(\d+).*backing-drops=(\d+) io-drops=(\d+)',log,re.M)
assert len(nominal)==4 and {v[:2]for v in nominal}=={(c,o)for c in ['false','true']for o in ['false','true']}
for c,o,n,pairs,calls,drops,io in nominal:assert (n,pairs,calls,drops,io)==('16','16','32','128','32')
nomrows=re.findall(r'^borrowed-nominal-allocation observed=(false|true) scope=(\d+) mode=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+)',log,re.M)
assert len(nomrows)==64
seen={}
for o,i,mode,bad,alloc,frame in nomrows:
 key=o,int(i),bad;assert key not in seen and int(mode)==int(i)%2 and int(alloc)>0 and frame=='1';seen[key]=int(alloc),int(frame)
assert set(seen)=={(o,i,bad)for o in ['false','true']for i in range(16)for bad in ['false','true']}
for key,value in seen.items():assert value==seen[key[:-1]+('true'if key[-1]=='false'else'false',)]
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed_tests=5,filtered_tests=50,incoming_invalid_rows=18,old_mixed_invalid_rows=12,nominal_scope_override=16,run_calls=392,incoming_remember_calls=72,physical_backing_disposals=1448,native_IO_disposals=464,artifacts=22,observer_prefixes=7,allocator_patch_proofs=patches,qualification='Actual complete focused five-test affected command at unchanged compiler379cf2c. All paired allocator deltas, nominal/expired/moved/order and native Pending identity/GC controls execute; each per-run source bounds its state. Explicit16nominal scopes and fixed matrices are not default stress, Source/canonical cancellation/ACK, VM faults, full workspace or independent review/issue acceptance.')
(out/'affected-arguments-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='allocator_patch_proofs'}))
