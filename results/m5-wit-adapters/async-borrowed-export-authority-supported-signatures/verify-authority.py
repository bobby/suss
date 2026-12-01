#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert hashlib.sha256(log.encode()).hexdigest()==r['log_sha256']
assert a['compiler']==['5917f74a464c5181bddbb7d959dcb8142e2317d5921323070c63cf9d801cc9d8'] and not a['artifacts']
summaries=re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; 0 measured; (\d+) filtered',log)
assert summaries==[('4','0','0','47'),('2','0','0','9')],summaries
rows=re.findall(r'incoming-borrow-authority profile=(scalar|nested|method|static) canonical=(false|true) positive-Macro-witness=true invalid-cases=5 before-user-effects=true runtime-execution=false',log)
assert len(rows)==8 and set(rows)=={(profile,c) for profile in ['scalar','nested','method','static'] for c in ['false','true']}
assert 'incoming-borrow-authority positive-witnesses=8 invalid-cases=40' in log
assert 'static-authority invalid-cases=14 positive-Macro-witnesses=6' in log
assert 'static-export-authority invalid-cases=19 positive-Macro-witnesses=4' in log
assert 'standalone-pre-macro rejected=15 positive-effect-witnesses=3 resource-component-execution=false zero-async-imports=true' in log
for line in log.splitlines():
 if any(marker in line for marker in ['async-owned-pre-macro=', 'static-authority invalid=', 'static-export-authority invalid=', 'standalone-pre-macro case=']):assert 'Compiled macro expansion failed' not in line,line
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),selected_tests_passed=6,incoming_profiles=8,incoming_positive_Macro_witnesses=8,incoming_invalid_cases_before_Macro=40,standalone_positive_witnesses=3,standalone_invalid_cases=15,source_qualified_static_controls=True,qualification='Phase-only evidence. Both requested actual harnesses complete their selected controls; other tests are explicitly filtered. No component/program runtime, full workspace or issue acceptance is claimed.')
(p/'authority-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
