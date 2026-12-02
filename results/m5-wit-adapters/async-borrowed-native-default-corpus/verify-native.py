#!/usr/bin/env python3
"""Verify the actual complete native borrowed-resource command and retained bytes."""
from pathlib import Path
import gzip,hashlib,json,re
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));p=json.loads((out/'artifact-identities.json').read_text());raw=gzip.decompress((out/'command.log.gz').read_bytes());log=raw.decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert hashlib.sha256(raw).hexdigest()==r['log_sha256']
assert 'test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 35 filtered out' in log
assert r['command'].count('async_borrowed_imports::')==1 and r['command'].count('async_borrowed_imports::generated::')==1
assert not any('SCOPES=' in v for v in r['command'])
success=re.findall(r'^test (async_borrowed_imports::[A-Za-z0-9_:]+) \.\.\. ok$',log,re.M)
assert len(success)==len(set(success))==12 and not any('::generated::' in name for name in success)
for name in p['executed_sources']:assert hashlib.sha256((out/'executed-source'/name).read_bytes()).hexdigest()==r['inputs'][name]
blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];assert row['name']not in blobs;blobs[row['name']]=data
assert len(blobs)==55 and len(p['observer_prefixes'])==22
for row in p['observer_prefixes']:assert blobs[row['observed']].startswith(blobs[row['base']])
# Summaries must enumerate every native stress configuration, each at its actual default.
stress=[]
profiles={'async-borrowed-method':2,'async-borrowed-overlap':2,'async-borrowed-guarded':2,'async-borrowed-source-cancel':2,'async-borrowed-nested':8,'borrowed-nominal':4,'borrowed-own-result':2}
for prefix,count in profiles.items():
 rows=re.findall(r'^'+prefix+r' (.*scopes=\d+.*)$',log,re.M);assert len(rows)==count,(prefix,len(rows))
 keys=[]
 for line in rows:
  fields=dict(re.findall(r'([A-Za-z][A-Za-z0-9_-]*)=([^ ]+)',line));assert fields['scopes']=='10000'
  assert fields.get('observed')in['false','true'];keys.append(tuple((k,fields[k])for k in ['counted','static','canonical','observed']if k in fields))
  stress.append(dict(profile=prefix,fields=fields))
 assert len(keys)==len(set(keys)),prefix
assert len(stress)==22
assert {(v['fields']['static'],v['fields']['canonical'],v['fields']['observed'])for v in stress if v['profile']=='async-borrowed-nested'}=={(s,c,o)for s in ['false','true']for c in ['false','true']for o in ['false','true']}
assert {(v['fields']['counted'],v['fields']['observed'])for v in stress if v['profile']=='borrowed-nominal'}=={(c,o)for c in ['false','true']for o in ['false','true']}
# Fixed malformed-argument matrices remain fixed matrices, not 10,000-scope claims.
arguments=re.findall(r'^borrowed-arguments counted=(false|true) canonical=(false|true) observed=(false|true) cases=(\d+) pairs=(\d+) calls=(\d+) backing-drops=(\d+) io-drops=(\d+)',log,re.M)
assert len(arguments)==8 and {x[:3]for x in arguments}=={(t,c,o)for t in ['false','true']for c in ['false','true']for o in ['false','true']}
assert all(x[3:]==('12','12','24','72','24')for x in arguments)
argument_rows=re.findall(r'^borrowed-arguments-allocation canonical=(false|true) observed=(false|true) row=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+)',log,re.M);assert len(argument_rows)==96
seen={}
for c,o,i,bad,alloc,frame in argument_rows:
 key=(c,o,int(i),bad);assert key not in seen and int(alloc)>0 and frame=='1';seen[key]=(int(alloc),int(frame))
assert set(seen)=={(c,o,i,bad)for c in ['false','true']for o in ['false','true']for i in range(12)for bad in ['false','true']}
for key,delta in seen.items():assert delta==seen[key[:-1]+('true'if key[-1]=='false'else'false',)]
nominal_rows=re.findall(r'^borrowed-nominal-allocation observed=(false|true) scope=(\d+) mode=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+)',log,re.M);assert len(nominal_rows)==40000
seen={}
for o,i,mode,bad,alloc,frame in nominal_rows:
 key=(o,int(i),bad);assert key not in seen and int(mode)==int(i)%2 and int(alloc)>0 and frame=='1';seen[key]=(int(alloc),int(frame))
assert set(seen)=={(o,i,bad)for o in ['false','true']for i in range(10000)for bad in ['false','true']}
for key,delta in seen.items():assert delta==seen[key[:-1]+('true'if key[-1]=='false'else'false',)]
ready=re.findall(r'^borrowed-own-result-ready scope=(\d+) cancel=(false|true) lease-rows=(\d+) pending-operations=(\d+)',log,re.M);retired=re.findall(r'^borrowed-own-result-target-retired scope=(\d+) cancel=(false|true) lease-rows=(\d+)',log,re.M)
assert len(ready)==len(retired)==10000 and {int(x[0])for x in ready}=={int(x[0])for x in retired}==set(range(10000))
for i,c,rows,operations in ready:assert c==str(int(i)%2==0).lower() and (rows,operations)==('2','1')
for i,c,rows in retired:assert c==str(int(i)%2==0).lower() and rows=='1'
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
counter_proofs=[]
for stem in ['borrowed-arguments-counted-true-canonical-'+c+'-observed-'+o for c in ['false','true']for o in ['false','true']]+['borrowed-nominal-counted-true-observed-'+o for o in ['false','true']]:counter_proofs+=counter_changes(blobs[stem+'-production'],blobs[stem+'-executed'],stem)
assert len(counter_proofs)==12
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
vm_proofs=[]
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
 vm_proofs.append(dict(mode=mode,only_changed_component_section=component,only_changed_core_section=10,only_changed_local_function=function,one_inserted_unreachable_byte=0,matching_insertion_offsets=offsets,all_original_instructions_and_other_functions_modules_retained=True))
assert len(vm_proofs)==3

events=re.findall(r'^async-borrowed-event6 observed=(false|true) cases=(\d+) modes=3 .*backing-drops=(\d+) IO-drops=16 native-slots<=2',log,re.M);assert len(events)==2 and {x[0]for x in events}=={'false','true'}and all(x[1:]==('6','12')for x in events)
def core_modules(data):return [raw for kind,raw in sections(data)if kind==1]
base=blobs['async-borrowed-event6-template-baseline'];template=blobs['async-borrowed-event6-template'];assert len(core_modules(base))==2 and core_modules(template)==core_modules(base)
compositions=[]
for o in ['false','true']:
 source=blobs['async-borrowed-event6-source-observed-'+o];caller=blobs['async-borrowed-event6-caller-observed-'+o];assert caller.count(source)==1 and core_modules(caller)==core_modules(template)
 compositions.append(dict(observed=o,exact_source_embedded_once=True,original_core_modules=2,source_sha256=hashlib.sha256(source).hexdigest(),caller_sha256=hashlib.sha256(caller).hexdigest()))
# Derive physical totals from actual printed summaries, preserving fixed controls.
backings=io=0
for row in stress:
 f=row['fields'];backings+=int(f.get('backing-drops','0'));io+=int(f.get('IO-drops',f.get('io-drops',f.get('operation-drops',f.get('native-operations','0')))))
expected_per_scope={'async-borrowed-method':(1,1),'async-borrowed-overlap':(1,2),'async-borrowed-guarded':(2,1),'async-borrowed-source-cancel':(1,2),'async-borrowed-nested':(1,1),'borrowed-nominal':(8,2),'borrowed-own-result':(4,2)}
for row in stress:
 f=row['fields'];n=int(f['scopes']);expected_backing,expected_io=expected_per_scope[row['profile']]
 assert int(f['backing-drops'])==expected_backing*n
 assert int(f.get('IO-drops',f.get('io-drops',f.get('operation-drops',f.get('native-operations','0')))))==expected_io*n
assert backings==580000 and io==320000,(backings,io)
summary=dict(head=r['head'],compiler=p['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed_tests=12,filtered_tests=35,stress_configurations=22,scopes_per_stress_configuration=10000,total_native_stress_scopes=220000,stress_physical_backing_drops=backings,stress_native_io_drops=io,fixed_argument_calls=192,fixed_argument_backing_drops=576,fixed_argument_io_drops=192,canonical_event6_cases=12,canonical_event6_backing_drops=24,canonical_event6_io_drops=32,healthy_fault_controls=4,healthy_fault_backing_drops=10,healthy_fault_io_drops=2,failed_stores_consumed=10,failed_store_backing_drops=40,failed_store_io_drops=20,artifacts=len(blobs),observer_prefixes=len(p['observer_prefixes']),allocator_patch_proofs=counter_proofs,vm_patch_proofs=vm_proofs,exact_source_caller_compositions=compositions,actual_stress_summaries=stress,qualification='Actual complete selected native borrowed-module command, excluding independently passed generated Rust defaults. Fixed argument/cancellation/fault matrices retain their actual counts. Failed Stores are consumed before native-only traces and are not healthy counter observations. Scope defaults and artifact identities do not certify whole workspace or independent promotion review.')
(out/'native-default-proof.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps({k:v for k,v in summary.items()if k not in ['allocator_patch_proofs','vm_patch_proofs','exact_source_caller_compositions','actual_stress_summaries']}))
