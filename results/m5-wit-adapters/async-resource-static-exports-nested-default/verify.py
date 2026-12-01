from pathlib import Path
import gzip,json,hashlib,re,sys
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 30 filtered' in log
assert r['command'][0:3]==['env','-u','SUSS_ASYNC_STATIC_EXPORT_NESTED_SCOPES']
rows=re.findall(r'^static-export-nested canonical=(false|true) observed=(false|true) scopes=(\d+) physical-backings=(\d+) shapes=None-empty-single-pair exact-wide-unicode-nul=true typed-and-caught-errors=true old-aliases-rejected=true native-root-Pending=true checked-Pending-GC=(\d+) checked-return-GC=(\d+) operation-drops=(\d+) queried-drivers=2-if-observed live=0 native-slots<=2',log,re.M)
assert len(rows)==4 and {(a,b) for a,b,*_ in rows}=={(a,b) for a in ['false','true'] for b in ['false','true']}
assert all(tuple(map(int,row[2:]))==(10000,7500,10000,10000,10000) for row in rows)
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==4 and len(p['observer_prefixes'])==2
blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
for provider in ['false','true']:
 stem='static-export-nested-canonical-'+provider+'-observed-';assert blobs[stem+'true'].startswith(blobs[stem+'false'])
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),configurations=4,scopes_per_configuration=10000,total_scopes=40000,physical_backings=30000,operation_drops=40000,checked_pending_gc=40000,checked_return_gc=40000,actual_artifacts=4,exact_observer_prefixes=2,qualification='Actual default nested static-export native corpus. Independently decoded wide/Unicode/NUL and exact physical native identities, none/empty/single/pair shapes, typed/caught errors, stale aliases, bounded observed lifetime counters and two reusable native slots. No whole-heap/RSS bound, generated Rust, allocator-attempt/nominal-wrong-provider or full workspace/review gate claim.')
(out/'nested-default-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
