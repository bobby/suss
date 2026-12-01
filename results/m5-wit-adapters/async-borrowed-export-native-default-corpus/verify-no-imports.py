#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());raw=gzip.decompress((p/'command.log.gz').read_bytes());log=raw.decode()

def selected(name):return name.startswith('incoming-borrow-no-async-imports-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1

assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs'] and hashlib.sha256(raw).hexdigest()==r['log_sha256']
assert 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert 'selected-async-imports=0 selected-sync-imports=3 async-exports=1 complete-import-mappings=true' in log
blobs={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']};assert len(blobs)==2
for row in a['artifacts']:assert hashlib.sha256(blobs[row['name']]).hexdigest()==row['sha256'] and len(blobs[row['name']])==row['bytes']
assert blobs['incoming-borrow-no-async-imports-observed-true'].startswith(blobs['incoming-borrow-no-async-imports-observed-false'])
rows=re.findall(r'incoming-no-async-imports observed=(false|true) scopes=(\d+) pairs=(\d+) caller-physical-drops=(\d+) source-completions=(\d+) native-async-IO=0 canonical-owner-destructor-calls=0 checked-Pending-GC=(\d+) checked-return-GC=(\d+) no-inline-or-duplicate-completion=true driver-queries-per-pair=(\d+) live=0 native-slots<=2',log)
assert len(rows)==2 and {row[0] for row in rows}=={'false','true'}
overrides=[x for x in r['command'] if x.startswith('SUSS_ASYNC_BORROWED_EXPORT_NO_IMPORT_SCOPES=')];assert len(overrides)<=1
expected=int(overrides[0].split('=',1)[1]) if overrides else 10000
for observed,*values in rows:
 scopes,pairs,drops,completions,pgc,rgc,drivers=map(int,values);assert scopes==pairs==expected and scopes>=16 and drops==completions==pgc==2*scopes and rgc==scopes
 assert drivers==(1 if observed=='true' else 0)
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='explicit override' if overrides else 'default',scopes_per_variant=expected,pairs=2*expected,caller_physical_drops=4*expected,Source_completions=4*expected,native_async_IO=0,canonical_owner_destructor_calls=0,checked_pending_gc=4*expected,checked_return_gc=2*expected,artifacts=2,observer_prefixes=1,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(p/'no-imports-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
