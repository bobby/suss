from pathlib import Path
import gzip,json,hashlib,re,sys
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'ok. 2 passed; 0 failed; 0 ignored; 0 measured; 29 filtered' in log
rows=re.findall(r'^static-export-event6-pending observed=(false|true) distinct=(false|true) mode=(\d) guest-ready-probe=true actual-cancel-ack=true target-retired-before-ack=true pending-sibling-isolated=true checked-sibling-Pending-GC=true backing-drops=(\d+) io-drops=(\d+)',log,re.M)
assert len(rows)==12 and {(a,b,int(c)) for a,b,c,_,_ in rows}=={(a,b,c) for a in ['false','true'] for b in ['false','true'] for c in range(3)}
assert all(int(d)==int(e)==(4 if c=='0' else 5) for a,b,c,d,e in rows)
ready=re.findall(r'^static-export-event6-ready observed=(false|true) distinct=(false|true) scope=(\d+) real-ready-root=true checked-sibling-Pending-GC=true source-owner-retained-before-handoff=true explicit-source-close=1 typed-caller-owner-dispose=1 backing-drops=4 io-drops=4 source-canonical-drops=1',log,re.M)
assert len(ready)==64 and {(a,b,int(c)) for a,b,c in ready}=={(a,b,c) for a in ['false','true'] for b in ['false','true'] for c in range(16)}
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==8 and len(p['observer_prefixes'])==2
blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
# Parse component structure independently of the Rust caller adapter.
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
proofs=[]
for mode,fixture in [('pending','canonical_owned_event6_export_pair'),('ready','canonical_owned_export_ready_cancel')]:
 original=(out/'executed-source/crates/suss-compile/tests/fixtures'/(fixture+'.wasm')).read_bytes();cores=[data for key,data in sections(original) if key==1];assert len(cores)==2
 template=(out/'executed-source/crates/suss-compile/tests/fixtures'/('canonical_static_export_'+mode+'_cancel.wasm')).read_bytes();before=sections(template);assert [data for key,data in before if key==1]==cores
 for observe in ['false','true']:
  stem='static-export-event6-'+mode;source=blobs[stem+'-source-observed-'+observe];caller=blobs[stem+'-caller-observed-'+observe];after=sections(caller)
  assert [data for key,data in after if key==1]==cores
  assert [data for key,data in after if key==4]==[source]
  assert len(before)==len(after) and [key for key,data in before]==[key for key,data in after]
  assert all(a==b for a,b in zip(before,after) if a[0] !=4)
  assert caller.count(source)==1
  proofs.append(dict(profile=mode,observed=observe,exact_unchanged_caller_core_modules=2,exact_source_embedding_occurrences=1,only_changed_sections='exact nested source substituted into explicit static-provider/selected-interface template; original caller cores retained',source_bytes=len(source)))
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),pending_pairs=12,ready_pairs=64,same_and_distinct_export_paths=True,physical_backing_drops=sum(int(row[3]) for row in rows)+4*len(ready),native_operation_drops=sum(int(row[4]) for row in rows)+4*len(ready),actual_artifacts=8,exact_source_prefixes=2,composition_proofs=proofs,qualification='Static member exports with explicit canonical storage and static namespace providers, both used by Source. Pending provider blocker owns backing natively; both sibling native calls retain rooted operation records at ACK. Pending profile uses scalar results with internal Ready unclaimed owners; Ready profile transfers actual own<counter> through static inputs/results and caller task.return. Root status/close controls are explicit. No claim about alternative named providers or own<marker> namespace handles in this matrix, nested-own packet cancellation, generated Rust, 10000 nested-default or full workspace/review acceptance.')
(out/'canonical-event6-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items() if k!='composition_proofs'}|dict(composition_proofs=len(proofs))))
