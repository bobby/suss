from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
summary=re.findall(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out',log);assert len(summary)==1
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and len(a['artifacts'])==8 and len(a['observer_prefixes'])==2
blobs={v['name']:gzip.decompress((p/(v['name']+'.wasm.gz')).read_bytes())for v in a['artifacts']}
rows=re.findall(r'^local-arguments-allocation observed=(false|true) row=(\d+) invalid=(false|true) canonical-delta=(\d+) frame-delta=(\d+) Source-owned-backing=true source-order=true expired-consumer-provider-views=true pending-sibling-through-target-drop=true$',log,re.M)
assert len(rows)==72;seen={}
for o,row,bad,canonical,frame in rows:
 key=(o,int(row),bad);assert key not in seen and int(canonical)>0 and frame=='2';seen[key]=(int(canonical),2)
expected={(o,row,bad)for o in ['false','true']for row in range(18)for bad in ['false','true']};assert set(seen)==expected
for o,row,bad in expected:assert seen[o,row,bad]==seen[o,row,'true'if bad=='false'else'false']
witness=re.findall(r'^local-arguments-rejection observed=(false|true) row=(\d+) invalid=(false|true) Native-witnesses=([01]) actual-order-code=(\d+)$',log,re.M)
assert len(witness)==72 and {(o,int(row),bad)for o,row,bad,*_ in witness}==expected
for o,row,bad,count,code in witness:assert (int(count),int(code))==((1,6 if row=='11'else 27)if bad=='true'else(1,0))
summaries=re.findall(r'^local-arguments observed=(false|true) invalid-cases=18 paired-commands=36 caller-Source-destructors=72 callee-Source-destructors=144 all-Source-destructors=216 Native-IO=108 checked-Pending-GC=72 checked-return-GC=36 actual-Source-provider=true actual-Source-consumer=true extra-transfer-allocations=0 source-order=true Source-map-identity=true pool-slots<=6 live=0$',log,re.M);assert summaries==['false','true']
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_arguments.rs').read_text();programs={k:v for k,v in re.findall(r'const (API|PROVIDER|CONSUMER): &str = r#"(.*?)"#;',source,re.S)};assert set(programs)=={'API','PROVIDER','CONSUMER'}
aot=re.findall(r'^public-file-aot local-arguments role=(provider|consumer) complete-imports=(\d+) complete-exports=(\d+) resource-contexts=2 upstream-nested-own-borrow=true compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M);assert len(aot)==2
for role,imports,exports,compiler,program,wit in aot:
 assert (int(imports),int(exports))==((5,7)if role=='provider'else(8,4));assert compiler==a['compiler'][0] and hashlib.sha256(programs[role.upper()].encode()).hexdigest()==program and hashlib.sha256(programs['API'].encode()).hexdigest()==wit
compact=lambda s:re.sub(r'\s+','',s)
for text in ['drop(store);','assert_eq!(nested,[provider,consumer])','t.guarded==vec![(row,if invalid{if row==11{6}else{27}}else{0})]','Some(delta)==control_delta','delta[0]>0&&delta[1]==2','a.resource_drop_concurrent(accessor).await?','b.resource_drop_concurrent(accessor).await?','!t.released.contains(&30)','Source duplicate identity','consumer_stats[0].call_concurrent(accessor,()).await?.0==c&&provider_stats[0].call_concurrent(accessor,()).await?.0==p','driver_names(&provider,1)','driver_names(&consumer,3)']:
 assert compact(text)in compact(source),text
assert '(identical? (nth states i) (suss.resource/state (nth owners i)))'in programs['PROVIDER']
assert '(identical? donor-state (suss.resource/state donor))'in programs['PROVIDER']
assert '(host/guarded row (reduce (fn [code step] (+ (* code 4) (case step :taken 1 :views 2 :ticket 3))) 0 @effects))'in programs['CONSUMER']
assert 'ResourceTable'not in source and 'ResourceType::host'not in source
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
patches=[];compositions=[]
for observed in ['false','true']:
 provider=blobs[f'local-arguments-provider-observed-{observed}-production'];original=blobs[f'local-arguments-consumer-observed-{observed}-production'];executed=blobs[f'local-arguments-consumer-observed-{observed}-executed'];outer=blobs[f'local-arguments-observed-{observed}-composed']
 assert [v for k,v in sections(outer)if k==4]==[provider,executed]
 patches+=counter_changes(original,executed,f'consumer-observed-{observed}')
 compositions.append(dict(observed=observed,exact_components=2,provider_sha256=hashlib.sha256(provider).hexdigest(),executed_consumer_sha256=hashlib.sha256(executed).hexdigest(),Rust_resource_provider=False))
assert len(patches)==4 and log.count('local-arguments-composition exact-Source-provider=true exact-Source-consumer=true components=2 Rust-resource-provider=false')==2
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=int(summary[0]),invalid_cases=18,original_observed_variants=2,matching_valid_controls=36,actual_Native_rejection_order_witnesses=36,matched_control_Native_witnesses=36,overlapping_pair_runs=72,export_calls=144,caller_canonical_Source_destructors=144,callee_Source_destructors=288,all_Source_destructors=432,Native_IO=216,actual_post_Pending_GC=144,return_GC=72,canonical_allocator_deltas={o:sorted({v[0]for k,v in seen.items()if k[0]==o})for o in ['false','true']},target_frames_per_run=2,extra_canonical_allocations_per_invalid_call=0,provider_local_resource_contexts=2,private_provider_consumer_drivers=4,artifacts=8,exact_Source_observer_prefixes=2,exact_two_Source_compositions=compositions,allocator_byte_proofs=patches,Source_WIT_profiles_reconstructed=2,qualification='Actual Source-defined resources provided by one Suss component to another Suss consumer. Eighteen bad-argument cases pair with matching valid controls while a separate borrowed sibling stays Pending. Native scalar witnesses prove each actual rejection and evaluated-argument order, alongside independently decoded Source identities/context/values and actual Source map identity across suspension. Allocation/frame deltas equal controls; counter patches retain all original instructions except four added counter instructions and one getter per module. Caller destruction preserves the sibling, consumer/provider scopes independently expire before Native reads and all bounded state retires. Source state is not substituted by Rust Box allocations; Native hooks are observations/I/O only. Fixed matrix, not stress defaults/SDK owning transport/full workspace/issue/review acceptance; heaps/RSS unmeasured.')
(p/'local-arguments-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k not in ['exact_two_Source_compositions','allocator_byte_proofs']}|dict(exact_compositions=len(compositions),allocator_byte_proofs=len(patches))))
