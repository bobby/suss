from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete']and r['exit_code']==0 and r['head_unchanged']and not r['changed_inputs']
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==13 and len(a['observer_prefixes'])==6
healthy=re.findall(r'^local-fault-healthy observed=(false|true) caught=(false|true) Source-catch-observable=true actual-caller-Source-destructors=1 backing-live=0$',log,re.M)
assert len(healthy)==4 and set(healthy)=={(o,c)for o in ['false','true']for c in ['false','true']}
modes=['native-operation','native-cleanup','export-write','import-read','returned-free']
pattern=r'^local-failed-Store-consumed mode=(\S+) observed=(false|true) actual-native-entries=(\[[^\n]*?\]) Source-destructor-attempts=(\[[^\n]*?\]) returned=(\[[^\n]*?\]) IO-drops=(\[[^\n]*?\]) sibling-never-released=true no-Source-recovery=true physical-heap-not-measured=true error='
rows=list(re.finditer(pattern,log,re.M));assert len(rows)==10 and {(v[1],v[2])for v in rows}=={(m,o)for m in modes for o in ['false','true']}
for row in rows:
 mode,observed,entries,dtors,returned,io=row.groups();entries=json.loads(entries)
 assert sorted(json.loads(io))==[10,20]
 assert json.loads(returned)==([]if mode=='native-operation'else[10])
 assert json.loads(dtors)==([456]if mode=='native-cleanup'else[])
 assert sorted(entries)==([10,20]if mode in ['native-operation','import-read']else[10,20,777])
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_faults.rs').read_text();program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-faults complete-exports=4 no-imported-provider=true compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M);assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for fragment in ['drop(store);let error=result.expect_err','!s.reads.contains(&999)','s.released, [10].into_iter().collect()','assert_eq!(names.len(), 2)','mode == "native-cleanup"','ResourceAny']:
 assert compact(fragment)in compact(source),fragment
blobs={v['name']:gzip.decompress((p/(v['name']+'.wasm.gz')).read_bytes())for v in a['artifacts']}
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
for mode in modes:
 production=blobs['local-fault-production'];original=blobs['local-fault-'+mode+'-observed-false'];observed=blobs['local-fault-'+mode+'-observed-true'];assert observed.startswith(original)
 if mode.startswith('native-'):assert original==production;continue
 before,after=sections(production),sections(original);assert len(before)==len(after)
 changes=[i for i,(x,y)in enumerate(zip(before,after))if x!=y];assert len(changes)==1;component=changes[0];assert before[component][0]==after[component][0]==1
 old,new=sections(before[component][1]),sections(after[component][1]);assert len(old)==len(new)
 changes=[i for i,(x,y)in enumerate(zip(old,new))if x!=y];assert len(changes)==1;code=changes[0];assert old[code][0]==new[code][0]==10
 old,new=bodies(old[code][1]),bodies(new[code][1]);assert len(old)==len(new)
 changes=[i for i,(x,y)in enumerate(zip(old,new))if x!=y];assert len(changes)==1;function=changes[0];x,y=old[function],new[function];assert len(y)==len(x)+1
 offsets=[i for i,byte in enumerate(y)if byte==0 and y[:i]+y[i+1:]==x];assert offsets
 expected=re.findall(r'^local-fault-injection mode='+re.escape(mode)+r' codec=0 function=(\d+) one-inserted-unreachable=true all-original-instructions-retained=true$',log,re.M);assert len(expected)==1
 for row in rows:
  if row[1]!=mode:continue
  tail=log[row.end():];frame=re.search(r'^\s*0:\s+0x[0-9a-f]+ - <unknown>!<wasm function (\d+)>',tail,re.M);assert frame and int(frame[1])==int(expected[0]),(mode,frame[1]if frame else None,expected)
 vm_proofs.append(dict(mode=mode,component_section=component,core_code_section=10,local_function=function,one_inserted_unreachable=True,matching_offsets=offsets,first_actual_trap_frame_matches_reported_function=int(expected[0]),all_other_original_bytes_retained=True))
assert len(vm_proofs)==3
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=9,healthy_cases=4,healthy_caller_Source_destructors=4,failed_Stores_consumed=10,failed_Native_IO_drops=20,Source_destructor_attempts_on_failed_Stores=2,callee_destruction_of_caller_owners=0,each_target_and_sibling_enters_exactly_once=True,artifacts=13,exact_prefixes=6,Source_WIT_profiles_reconstructed=1,VM_patch_proofs=vm_proofs,qualification='Actual local-resource Native operation/explicit Source-destructor failures and real export-WRITE/import-READ/returned-FREE VM traps. Entire failed Stores are consumed before Native-only traces, no Source recovery/diagnostics/GC/replay; unrelated sibling never released. Source-backed heap retirement is not counted as Source destructor execution or physical imported Box disposal. Healthy/private bounded controls are separate from fatal teardown. Fixed native matrix, not SDK/genuine defaults/input/owning-Ready/full-workspace/issue/review acceptance; heaps/RSS unmeasured.')
(p/'faults-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='VM_patch_proofs'}))
