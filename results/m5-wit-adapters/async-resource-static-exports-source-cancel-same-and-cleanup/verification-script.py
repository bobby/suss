import gzip,hashlib,json,re,sys
from pathlib import Path
root=Path(__file__).resolve().parents[2];label=sys.argv[1]
out=root/'target/probe/m5-async-resource-static-exports/results/m5-wit-adapters'/label
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()))
raw=gzip.decompress((out/'command.log.gz').read_bytes());assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged']
assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 27 filtered' in log
rows=re.findall(r'static-export-source-cancel-pair canonical=(true|false) observed=(true|false) scope=(\d+) target-export=(\d) sibling-export=(\d) same-export=(true|false) cleanup-Pending-repeat-cancel-false=true sibling-Pending-before-target-result=true',log)
assert len(rows)==64
for a in ['true','false']:
 for b in ['true','false']:
  group=[row for row in rows if row[:2]==(a,b)]
  assert len(group)==16 and [int(row[2]) for row in group]==list(range(16))
  for _,_,scope,target,sibling,same in group:
   scope=int(scope);target=int(target);sibling=int(sibling)
   assert target==scope%2 and sibling==(target if scope%4<2 else 1-target)
   assert (same=='true')==(target==sibling)
summaries=re.findall(r'static-export-source-cancel canonical=(true|false) observed=(true|false) scopes=(\d+) physical-backings=(\d+) native-operations=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) source-child-cancel=true awaited-finally=true cleanup-close-before-target-return=true sibling-isolated=true duplicate-cleanup-and-settled-cancel-false=true same-and-distinct-exports=true no-inline-cancel=true queried-drivers=2-if-observed live=0 native-slots<=4',log)
assert len(summaries)==4 and all(tuple(map(int,row[2:]))==(16,64,64,48,16) for row in summaries)
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==4 and len(p['observer_prefixes'])==2
assert p['compiler_identities']==['2fd805f49c82108f988b3869eeefe207ef393ef3bd2bf5bad746fcb07a4ccd46']
proof=dict(head=r['head'],compiler=p['compiler_identities'][0],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),
 pairs=64,same_export_pairs=32,distinct_export_pairs=32,physical_backings=256,native_operations=256,
 pending_GC=192,return_GC=64,actual_artifacts=4,exact_observer_prefixes=2,
 qualification='Source-child cancellation only; both exact selected AS owning export aliases and explicit synchronous controls execute. Repeated request during Pending protected cleanup is false, cleanup closes before target response and sibling stays Pending. This is not canonical event6ACK, native/VM fault, generated-Rust, nested-default/full-workspace or broader M5 completion.')
(out/'source-cancel-expanded-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
