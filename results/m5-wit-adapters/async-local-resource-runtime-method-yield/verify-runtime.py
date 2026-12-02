#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out'in log
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']and len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
rows=re.findall(r'^local-runtime observed=(false|true) scopes=(\d+) pairs=(\d+) Source-caller-destructors=(\d+) native-IO=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) callee-disposals=0 one-selected-local-type=true drivers=(\d+) live=0$',log,re.M)
assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
overrides=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_SCOPES=')];assert len(overrides)==1;n=int(overrides[0].split('=',1)[1]);assert n==16
for o,*fields in rows:assert list(map(int,fields))==[n,n,2*n,2*n,2*n,2*n,n,1 if o=='true'else 0]
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_lifetimes.rs').read_text();compact=lambda s:re.sub(r'\s+','',s)
for fragment in ['owners[first].resource_drop_concurrent(accessor).await?','owners[last].resource_drop_concurrent(accessor).await?','n>>32==2','n>>32==1','assert_eq!(n >> 32, 0)','trace.lock().unwrap().reads.len() == reads','read.call_concurrent(accessor, (owners[first],))','drop(store);','identical? before (suss.resource/state owner)','previous local scope revived','suss.resource/await-borrows owner']:
 assert compact(fragment)in compact(source),fragment
assert 'ResourceTable'not in source and 'table.delete'not in source
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='explicit override',scopes_per_variant=n,variants=2,pairs=2*n,actual_Source_destructor_calls_by_caller=4*n,callee_caller_disposals=0,native_IO=4*n,wait_callback_entry_GC=4*n,destructor_callback_GC=4*n,actual_post_Pending_GC=4*n,return_GC=2*n,local_backing_live_sequence=[2,1,0],local_backing_slot_bound=2,every_private_driver_retired=True,artifacts=2,exact_prefixes=1,qualification='First actual local async method/native caller control through one named defining interface. Source map identity survives suspension/GC; real guest canonical destruction occurs while the sibling stays Pending. Saved views expire before a Native read probe, caller backing stays readable until explicit resource_drop_concurrent, and pool/driver state reuses bounded slots. Counts describe Source destructor calls, not imported Rust Box allocation identities or whole heaps. This focused override does not certify other local shapes, genuine defaults, cancellation, independent Rust, failures or workspace/review acceptance.')
(p/'runtime-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
