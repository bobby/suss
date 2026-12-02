#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent;r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));raw=gzip.decompress((p/'command.log.gz').read_bytes());s=raw.decode();a=json.loads((p/'artifact-identities.json').read_text())
assert r['complete'] and r['exit_code']==101 and r['head_unchanged'] and not r['changed_inputs']
assert hashlib.sha256(raw).hexdigest()==r['log_sha256'] and not a['artifacts']
assert 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 48 filtered out' in s
expected={(v,c)for v in ['scalar','nested','method','static']for c in ['false','true']}
rows=re.findall(r'^borrowed-export-probe profile=(scalar|nested|method|static) canonical=(false|true) public-AOT-error=(.+) runtime-cases=0$',s,re.M)
assert len(rows)==8 and {(v,c)for v,c,_ in rows}==expected
assert all('Exported resource handles require call-scope ownership adapters' in diagnostic for _,_,diagnostic in rows)
paths=re.findall(r'^borrowed-export-probe profile=(scalar|nested|method|static) canonical=(false|true) importing=(false|true) complete-selected-paths=(.+)$',s,re.M)
assert len(paths)==16 and {(v,c,i)for v,c,i,_ in paths}=={(v,c,i)for v,c in expected for i in ['false','true']}
assert a['compiler']==['d37501451d56c90268d045a1b2bd6f53efa5bc03974e477f5dc777559b4ec727']
print(json.dumps(dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),actual_public_aot_refusals=8,complete_mapping_witnesses=16,components=0,program_runtime_cases=0,qualification='Actual correctly mapped public file-AOT refusals only; not runtime or deeper contextual-identity evidence.')))
