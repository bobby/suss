"""Verify actual failed Stores and one inserted VM instruction per fault."""
from pathlib import Path
import gzip,json,re,hashlib
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 44 filtered out' in log
p=json.loads((out/'artifact-identities.json').read_text());blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
assert len(blobs)==13 and len(p['observer_prefixes'])==6
for row in p['observer_prefixes']:assert blobs[row['observed']].startswith(blobs[row['base']])
healthy=re.findall(r'^borrowed-fault-healthy observed=(false|true) caught=(false|true) backing-drops=(\d+) IO-drops=(\d+) source-catch-observable=true live=0',log,re.M)
assert len(healthy)==4 and {(x[0],x[1])for x in healthy}=={(o,c)for o in ['false','true']for c in ['false','true']}
for o,c,backing,io in healthy:assert(int(backing),int(io))==((3,0)if c=='true'else(2,1))
failed=re.findall(r'^borrowed-failed-store-consumed mode=(\S+) observed=(false|true) starts=(\{[^\n]+?\}) returned=(\[[^\n]*?\]) canonical=(\[[^\n]*?\]) backing=(\[[^\n]*?\]) IO=(\[[^\n]*?\]) live=\{\} sibling-never-released=true no-source-recovery=true error=',log,re.M)
modes=['native-operation','native-cleanup','export-write','import-read','returned-free'];assert len(failed)==10 and {(x[0],x[1])for x in failed}=={(m,o)for m in modes for o in ['false','true']}
for mode,observe,starts,returned,canonical,backing,io in failed:
 assert sorted(json.loads(backing))==[1,2,3,4] and sorted(json.loads(io))==[10,20]
 rows=re.findall(r'(10|20): \((\d+), (\d+), (\d+)\)',starts);assert len(rows)==2
 actual={int(ticket):(int(i),int(v),int(address))for ticket,i,v,address in rows};assert actual[10][1]==18446744073709551615 and actual[20][1]==9223372036854775815 and actual[10][0]!=actual[20][0] and actual[10][2]!=actual[20][2]
 assert json.loads(returned)==([]if mode=='native-operation'else[10]);assert json.loads(canonical)==([]if mode in ['native-operation','import-read']else[actual[10][0]])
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
for mode in ['native-operation','native-cleanup','export-write','import-read','returned-free']:
 stem='borrowed-fault-'+mode;production=blobs['borrowed-fault-production'];original=blobs[stem+'-observed-false'];observed=blobs[stem+'-observed-true'];assert observed.startswith(original)
 if mode.startswith('native-'):assert original==production;continue
 before,after=sections(production),sections(original);assert len(before)==len(after)
 changes=[i for i,(a,b) in enumerate(zip(before,after)) if a!=b];assert len(changes)==1
 component=changes[0];assert before[component][0]==after[component][0]==1
 old,new=sections(before[component][1]),sections(after[component][1]);assert len(old)==len(new)
 changes=[i for i,(a,b) in enumerate(zip(old,new)) if a!=b];assert len(changes)==1
 code=changes[0];assert old[code][0]==new[code][0]==10
 old,new=bodies(old[code][1]),bodies(new[code][1]);assert len(old)==len(new)
 changes=[i for i,(a,b) in enumerate(zip(old,new)) if a!=b];assert len(changes)==1
 function=changes[0];a,b=old[function],new[function];assert len(b)==len(a)+1
 offsets=[i for i,byte in enumerate(b) if byte==0 and b[:i]+b[i+1:]==a];assert offsets
 proofs.append(dict(mode=mode,only_changed_component_section=component,only_changed_core_section=10,only_changed_local_function=function,one_inserted_unreachable_byte=0,matching_insertion_offsets=offsets,all_original_instructions_and_other_functions_modules_retained=True))
assert len(proofs)==3
proof=dict(head=r['head'],compiler=p['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),healthy_controls=4,healthy_backing_drops=10,healthy_io_drops=2,failed_stores_consumed=10,failed_store_backing_drops=40,failed_store_io_drops=20,failed_store_rows=failed,independent_one_byte_vm_patch_proofs=proofs,artifacts=13,exact_observer_prefixes=6,qualification='Native/VM failures actually execute after both calls genuinely Pending. Entire failed Store is consumed before native-only error/trace formatting; no guest recovery/replay/GC afterward. Failed-Store disposal is not a healthy allocation/driver observation. Four separately healthy Source-catch/normal controls retain queried state assertions. Not default stress, Rust or complete workspace/review acceptance.')
(out/'failed-store-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k not in ['failed_store_rows','independent_one_byte_vm_patch_proofs']}|dict(independent_vm_patches=len(proofs))))
