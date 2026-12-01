#!/usr/bin/env python3
"""Verify actual incoming-scope failed Stores and real one-byte VM trap deltas."""
from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
out=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(out/'verify.py')],check=True)
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));manifest=json.loads((out/'artifact-identities.json').read_text());log=gzip.decompress((out/'command.log.gz').read_bytes()).decode()

def selected(name):return name.startswith('incoming-borrow-fault-')
manifest=dict(manifest,artifacts=[v for v in manifest['artifacts']if selected(v['name'])],observer_prefixes=[v for v in manifest['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(manifest['artifacts'])==13 and len(manifest['observer_prefixes'])==6

assert r['exit_code']==0 and 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert manifest['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(manifest['artifacts'])==13 and len(manifest['observer_prefixes'])==6
blobs={v['name']:gzip.decompress((out/(v['name']+'.wasm.gz')).read_bytes())for v in manifest['artifacts']}
assert 'incoming-fault complete-borrowed-async-exports=["run", "run-alt"] upstream-kind=true' in log
healthy=re.findall(r'^incoming-borrow-fault-healthy observed=(false|true) caught=(false|true) backing-drops=(\d+) IO-drops=(\d+) source-catch-observable=true incoming-caller-only-disposal=true live=0',log,re.M)
assert len(healthy)==4 and {(v[0],v[1])for v in healthy}=={(o,c)for o in ['false','true']for c in ['false','true']}
for o,c,drops,io in healthy:assert(int(drops),int(io))==((3,0)if c=='true'else(2,1))
rows=re.findall(r'^incoming-borrow-failed-store-consumed mode=(\S+) observed=(false|true) starts=(\{[^\n]+?\}) returned=(\[[^\n]*?\]) canonical=(\[[^\n]*?\]) backing=(\[[^\n]*?\]) IO=(\[[^\n]*?\]) live=\{\} sibling-never-released=true no-source-recovery=true caller-backing-only-Store-teardown=true error=',log,re.M)
modes=['native-operation','native-cleanup','export-write','import-read','returned-free'];assert len(rows)==10 and {(v[0],v[1])for v in rows}=={(m,o)for m in modes for o in ['false','true']}
for mode,o,starts,returned,canonical,backing,io in rows:
 assert sorted(json.loads(backing))==([1,2,3,4,5]if mode=='native-cleanup'else[1,2,3,4])
 assert sorted(json.loads(io))==[10,20]
 actual={int(ticket):(int(i),int(value),int(address))for ticket,i,value,address in re.findall(r'(10|20): \((\d+), (\d+), (\d+)\)',starts)}
 assert len(actual)==2 and actual[10][0]==1 and actual[20][0]==2 and actual[10][1]==18446744073709551615 and actual[20][1]==9223372036854775815 and actual[10][2]!=actual[20][2]
 assert json.loads(returned)==([]if mode=='native-operation'else[10])
 assert json.loads(canonical)==([5]if mode=='native-cleanup'else[])
s=(out/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_faults.rs').read_text();compact=lambda v:re.sub(r'\s+','',v)
for fragment in ['drop(store);let error = result.expect_err','!s.reads.contains(&999)','s.released, [10].into_iter().collect()','Resource::<HostCounter>::new_borrow(reps[0])','Resource::<HostCounter>::new_borrow(reps[1])','s.starts[&10]==expected[0]','host/open 456','host/open 123']:
 assert compact(fragment)in compact(s),fragment
entries=re.findall(r'^incoming-borrow-fault-native-entries mode=(\S+) observed=(false|true) entries=(\[[^\n]*?\])',log,re.M)
assert len(entries)==10 and {(m,o)for m,o,v in entries}=={(m,o)for m in modes for o in ['false','true']}
for m,o,v in entries:assert sorted(json.loads(v))==[1010,1020]
assert 'unexpected native invocation or replay' in s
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

vm_proofs=[]
for mode in ['native-operation','native-cleanup','export-write','import-read','returned-free']:
 stem='incoming-borrow-fault-'+mode;production=blobs['incoming-borrow-fault-production'];original=blobs[stem+'-observed-false'];observed=blobs[stem+'-observed-true'];assert observed.startswith(original)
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

proof=dict(head=r['head'],compiler=manifest['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),healthy_controls=4,healthy_backing_disposals=10,healthy_native_IO=2,failed_Stores_consumed=10,failed_backing_disposals=42,failed_native_IO=20,verified_native_entries=20,each_target_and_sibling_enters_exactly_once=True,caller_backings_consumed_by_failed_Store=20,only_canonical_destructor_attempts='Source-owned cleanup resource5 in the two native-cleanup failures; never caller1/2',artifacts=13,observer_prefixes=6,vm_patch_proofs=vm_proofs,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(out/'faults-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='vm_patch_proofs'}))
