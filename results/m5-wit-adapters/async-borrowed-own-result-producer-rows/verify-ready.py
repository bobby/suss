"""Verify Ready owning-result controls and retained artifacts without guest execution."""
from pathlib import Path
import gzip,hashlib,json,re
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());raw=gzip.decompress((p/'command.log.gz').read_bytes());assert r['complete']and r['exit_code']==0 and not r['changed_inputs']and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 45 filtered out' in log
rows=re.findall(r'^borrowed-own-result observed=(false|true) scopes=(\d+) pairs=(\d+) native-operations=(\d+) backing-drops=(\d+)',log,re.M);assert len(rows)==2 and {x[0]for x in rows}=={'false','true'};n=int(rows[0][1]);assert n>=16
for x in rows:assert tuple(map(int,x[1:]))==(n,n,2*n,4*n)
ready=re.findall(r'^borrowed-own-result-ready scope=(\d+) cancel=(false|true) lease-rows=(\d+) pending-operations=(\d+)',log,re.M);retired=re.findall(r'^borrowed-own-result-target-retired scope=(\d+) cancel=(false|true) lease-rows=(\d+)',log,re.M)
assert len(ready)==len(retired)==n and {int(x[0])for x in ready}=={int(x[0])for x in retired}==set(range(n))
for i,c,l,j in ready:assert c==str(int(i)%2==0).lower() and l=='2'and j=='1'
for i,c,l in retired:assert c==str(int(i)%2==0).lower()and l=='1'
blobs={}
for x in a['artifacts']:
 b=gzip.decompress((p/(x['name']+'.wasm.gz')).read_bytes());assert len(b)==x['bytes']and hashlib.sha256(b).hexdigest()==x['sha256'];blobs[x['name']]=b
assert len(blobs)==2 and len(a['observer_prefixes'])==1
for x in a['observer_prefixes']:assert blobs[x['observed']].startswith(blobs[x['base']])
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_pairs=2*n,native_operations=4*n,physical_backing_drops=8*n,checked_pending_gc=4*n,checked_final_gc=2*n,claimed_and_cancelled_targets_both_executed=True,producer_rows_include_pending_sibling=True,actual_ready_rows=ready,actual_target_retired_rows=retired,artifacts=2,observer_prefixes=1,qualification='Actual public-AOT native controls with borrowed receiver/own donor/own return. Ready future first status survives payload retirement; later native read is blocked. Rooted-row observations include Pending producers and are not counts of Ready physical resources. Explicit scope override is not default stress, Rust or full workspace/review acceptance.')
(p/'ready-own-result-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k not in ['actual_ready_rows','actual_target_retired_rows']}))
