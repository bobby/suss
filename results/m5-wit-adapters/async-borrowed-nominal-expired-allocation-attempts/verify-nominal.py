"""Check actual nominal/expired rows and reconstruct allocator-entry patches."""
from pathlib import Path
import gzip,json,re,hashlib
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 43 filtered out' in log
p=json.loads((out/'artifact-identities.json').read_text());blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
counted=len(blobs)==4;assert len(blobs)in[2,4] and len(p['observer_prefixes'])==1
pattern=r'^borrowed-nominal counted=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) calls=(\d+) native-origin-borrows-returned=(\d+) nominal-rejections=(\d+) expired-rejections=(\d+) backing-drops=(\d+) io-drops=(\d+) checked-borrow-return-GC=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+)'
summaries=re.findall(pattern,log,re.M);assert len(summaries)==2 and {x[1]for x in summaries}=={'false','true'}
scopes=int(summaries[0][2]);assert scopes>=16
for x in summaries:
 assert x[0]==str(counted).lower() and tuple(map(int,x[2:]))==(scopes,scopes,2*scopes,2*scopes,2*scopes,6*scopes,8*scopes,2*scopes,2*scopes,2*scopes,2*scopes)
for row in p['observer_prefixes']:assert blobs[row['observed']].startswith(blobs[row['base']])
rows=re.findall(r'^borrowed-nominal-allocation observed=(false|true) scope=(\d+) mode=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+)',log,re.M);seen={}
if counted:
 assert len(rows)==4*scopes
 for o,i,mode,invalid,alloc,frame in rows:
  key=(o,int(i),invalid);assert key not in seen and int(mode)==int(i)%2 and int(alloc)>0 and frame=='1';seen[key]=(int(alloc),int(frame))
 assert set(seen)=={(o,i,x)for o in ['false','true']for i in range(scopes)for x in ['false','true']}
 for key,delta in seen.items():assert delta==seen[key[:-1]+('true'if key[-1]=='false'else'false',)]
else:assert not rows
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
proofs=[]
for canonical in (['true'] if counted else []):
 for observe in ['false','true']:
  stem='borrowed-nominal-counted-true-observed-'+observe;before=sections(blobs[stem+'-production']);after=sections(blobs[stem+'-executed'])
  assert len(after)==len(before)+8;assert [key for key,data in after[len(before):]]==[6,7,8,11]*2
  assert [key for key,data in before]==[key for key,data in after[:len(before)]]
  changes=[i for i,(a,b) in enumerate(zip(before,after)) if a!=b];assert len(changes)==2 and all(before[i][0]==1 for i in changes)
  for index in changes:
   old,new=sections(before[index][1]),sections(after[index][1]);assert len(old)==len(new) and [key for key,data in old]==[key for key,data in new]
   changes2=[i for i,(a,b) in enumerate(zip(old,new)) if a!=b];assert {old[i][0] for i in changes2}=={1,3,6,7,10}
   appended={}
   for i in changes2:
    key,a=old[i];_,b=new[i]
    if key==10:continue
    an,at=u32(a,0);bn,bt=u32(b,0);assert bn==an+1 and b[bt:].startswith(a[at:]);appended[key]=b[bt+len(a[at:]):]
   assert appended[1]==b'\x60\x00\x01\x7e';assert appended[6]==b'\x7e\x01\x42\x00\x0b'
   code=next(i for i,(key,data) in enumerate(old) if key==10);a,b=bodies(old[code][1]),bodies(new[code][1]);assert len(b)==len(a)+1
   getter=b[-1];assert getter[:2]==b'\x00\x23';global_index,end=u32(getter,2);assert getter[end:]==b'\x0b'
   prefix=b'\x23'+leb(global_index)+b'\x42\x01\x7c\x24'+leb(global_index)
   changed=[i for i,(oldbody,newbody) in enumerate(zip(a,b)) if oldbody!=newbody];assert len(changed)==1;function=changed[0];oldbody,newbody=a[function],b[function];assert len(newbody)==len(oldbody)+len(prefix)
   offsets=[j for j in range(len(newbody)) if newbody[j:j+len(prefix)]==prefix and newbody[:j]+newbody[j+len(prefix):]==oldbody];assert offsets
   proofs.append(dict(canonical_provider=canonical,observed=observe,changed_component_core_section=index,changed_local_function=function,only_added_entry_instructions=['global.get counter','i64.const 1','i64.add','global.set counter'],counter_global=global_index,matching_insertion_offsets=offsets,one_appended_getter_and_type_function_global_export=True,all_original_instructions_other_functions_and_sections_retained=True))
assert len(proofs)==(4 if counted else 0)
proof=dict(head=r['head'],compiler=p['compiler'],counted=counted,seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scopes_each_variant=scopes,paired_controls=2*scopes,calls=4*scopes,owning_roundtrips=4*scopes,native_incoming_borrowed_calls=4*scopes,nominal_rejections=4*scopes,expired_rejections=12*scopes,backing_drops=16*scopes,io_drops=4*scopes,checked_borrow_return_gc=4*scopes,checked_pending_gc=4*scopes,checked_final_gc=4*scopes,actual_summary_rows=summaries,measured_allocator_rows=rows,allocator_byte_proofs=proofs,artifacts=len(blobs),exact_production_observer_prefixes=1,qualification='Actual distinct native types and incoming synchronous borrow, tested after expiry in an active async task; own sync roundtrip preserves physical identity and invalidates its Source alias. Counted derivatives retain separate runtime/source qualifications and preserve all original instructions. Production inputs are not extra executions in counted command. Not default10000, faults, Rust or complete workspace/review acceptance.')
(out/'nominal-expired-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k not in ['actual_summary_rows','measured_allocator_rows','allocator_byte_proofs']}|dict(allocator_byte_proofs=len(proofs))))
