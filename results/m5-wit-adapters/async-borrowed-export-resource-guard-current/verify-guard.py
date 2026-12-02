#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(a['artifacts'])==1 and len(a['observer_prefixes'])==0 and a['artifacts'][0]['name']=='resource-member-exports'
rows=re.findall(r'^resource-export-phase label="([^"]+)" positive-Macro-witness=(false|true) runtime-execution=false diagnostic=(.*)$',log,re.M)
assert len(rows)==2
assert rows[0][0:2]==('local async method without selected async imports','false') and 'Portable AOT resource function adapters remain unimplemented'in rows[0][2] and 'Compiled macro expansion failed'not in rows[0][2]
assert rows[1][0:2]==('supported incoming async borrow','true') and 'Compiled macro expansion failed during compiled macro invocation'in rows[1][2]
assert 'PASS exact selected imports/exports, two resource-member scopes, resource-bearing record retyping, physical Rust identity, moves, expired borrows, caught errors, exact u64 and single destructor'in log
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),complete_target_passed=2,filtered=0,negative_pre_Macro_local_case=1,positive_supported_borrowed_Macro_invocation=1,executed_synchronous_native_resource_test=1,actual_artifacts=1,qualification='Test-only authority expectation correction. The supported incoming borrowed root reaches the intentional throwing compiled Macro, while the unsupported local method rejects before Macro effects. The complete existing native synchronous resource-member test executes and its actual component is captured. No production fix, repeated native defaults or complete workspace/issue/review acceptance is claimed.')
(p/'guard-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
