import gzip,hashlib,json,re,sys
from pathlib import Path
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes())
assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged']
assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 28 filtered' in log
healthy=re.findall(r'static-export-fault-healthy observed=(true|false) source-error=(true|false) backing-drops=2 source-catch-observable=true checked-return-GC=true live=0',log)
assert len(healthy)==4 and set(healthy)=={(a,b) for a in ['true','false'] for b in ['true','false']}
modes=['native-operation','export-serialization','lift-before-receipt','returned-free','native-cleanup']
rows=re.findall(r'^static-export-failed-store-consumed mode=(\S+) observed=(false|true) starts=(\{[^\n]*?\}) returned=(\[[^\n]*?\]) canonical=(\[[^\n]*?\]) backing=(\[[^\n]*?\]) io=(\[[^\n]*?\]) probes=(\[[^\n]*?\]) live=\{\}',log,re.M)
assert len(rows)==10 and {(row[0],row[1]) for row in rows}=={(m,o) for m in modes for o in ['true','false']}
for mode,observe,starts,returned,canonical,backing,io,probes in rows:
 assert sorted(map(int,re.findall(r'(?:\{|, )(\d+):',starts)))==[100,101,200,201]
 assert 20 not in json.loads(returned)
 assert sorted(json.loads(backing))==[1,2,3,4] and sorted(json.loads(io))==[10,20]
 assert json.loads(canonical)==([1] if mode=='native-cleanup' else [])
 assert json.loads(probes)==([777] if mode=='export-serialization' else [])
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==17 and len(p['observer_prefixes'])==6
blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes())
 assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
def u32(b,at):
 value=0;shift=0
 while True:
  byte=b[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35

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
for mode in modes:
 stem='static-export-fault-'+mode;production=blobs[stem+'-production'];original=blobs[stem+'-observed-false'];observed=blobs[stem+'-observed-true'];assert observed.startswith(original)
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
 proofs.append(dict(mode=mode,only_changed_component_section=component,only_changed_core_section=10,only_changed_local_function=function,one_inserted_byte=0,matching_insertion_offsets=offsets,all_original_instructions_other_functions_modules_retained=True))
assert len(proofs)==3
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),healthy_controls=4,
 failed_stores=10,physical_backing_drops_after_failed_stores=40,native_operation_drops=20,actual_artifacts=17,exact_prefixes=6,
 vm_patch_proofs=proofs,qualification='Canonical-provider native/VM matrix only, original/observed with distinct AS export sibling. Healthy Source catch is observable; fatal errors never invoke catch/recovery. Finally777 legitimately runs before the later export serialization trap. Stores consume before native-only traces, with no guest reentry/GC/replay afterward. Byte reconstruction and actual executing traps are separate proof. Not event6ACK/generated-Rust/nested-default/full-workspace or full M5 acceptance.')
(out/'native-vm-fault-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items() if k!='vm_patch_proofs'}|dict(vm_patch_proofs=len(proofs))))
