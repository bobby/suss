from pathlib import Path
import gzip,json,re,hashlib,sys
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode();assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 31 filtered' in log
rows=re.findall(r'^static-export-allocation-attempts canonical=(false|true) observed=(false|true) case=(\d+) export=(\d+) control=(false|true) canonical-delta=(\d+) import-frame-delta=(\d+) other-codec-frame-delta=(\d+) paired-payload-and-outcome=true',log,re.M)
assert len(rows)==240;seen={}
for canonical,observe,case,export,control,alloc,frames,sibling in rows:
 key=(canonical,observe,int(case),int(export),control);assert key not in seen
 assert int(alloc)>0 and int(frames)==1 and int(sibling)==0;seen[key]=(int(alloc),int(frames),int(sibling))
expected={(c,o,i,e,x) for c in ['false','true'] for o in ['false','true'] for i in range(15) for e in range(2) for x in ['false','true']};assert set(seen)==expected
for key,delta in seen.items():assert delta==seen[key[:-1]+('true' if key[-1]=='false' else 'false',)]
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==8 and len(p['observer_prefixes'])==2;blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data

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
for canonical in ['false','true']:
 for observe in ['false','true']:
  stem='static-export-argument-allocations';suffix='-canonical-'+canonical+'-observed-'+observe;before=sections(blobs[stem+'-production'+suffix]);counted=blobs[stem+'-counted'+suffix];after=sections(counted)
  assert len(after)==len(before)+12;assert [key for key,data in after[len(before):]]==[6,7,8,11]*3
  assert [key for key,data in before]==[key for key,data in after[:len(before)]]
  changes=[i for i,(a,b) in enumerate(zip(before,after)) if a!=b];assert len(changes)==3 and all(before[i][0]==1 for i in changes)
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
assert len(proofs)==12
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),paired_controls=120,calls=240,canonical_and_frame_deltas_equal_within_each_pair=True,valid_import_frame_delta=1,other_codec_frame_delta=0,artifacts=8,exact_lifetime_observer_prefixes=2,allocator_byte_proofs=proofs,qualification='Actual canonical allocator and two codec frame-entry attempts, not net memory. Pairs share complete valid input/payload and typed outcome, including the closed-second-owner row. Invalid calls add no actual transfer allocation attempts. Lifetime observers run before entry instrumentation. Counted modules intentionally add counters/getters; uninstrumented production artifacts are retained without runtime claims for them in this run. This does not replace nominal wrong-provider/generated-Rust/full-workspace/review acceptance.')
(out/'allocation-attempt-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items() if k!='allocator_byte_proofs'}|dict(allocator_byte_proofs=len(proofs))))
