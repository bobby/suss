#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 58 filtered out' in log
assert not any('SCOPES='in v for v in r['command']) and r['command'].count('async_borrowed_exports::generated_rust::')==1 and '--skip'not in r['command']
tests=re.findall(r'^test (async_borrowed_exports::generated_rust::[A-Za-z0-9_:]+) \.\.\. ok$',log,re.M);assert len(tests)==len(set(tests))==3
assert len(a['artifacts'])==18 and len(a['observer_prefixes'])==3
obs=json.loads((p/'native-process-observation.json').read_text());assert obs['scope_environment']=={}and obs['head_at_observation']==r['head']and obs['cgroup']==r['cgroup']
assert obs['actual_argv'][1:]==['async_borrowed_exports::generated_rust::','--test-threads=2','--nocapture']
for name in ['scalar','nested','zero']:subprocess.run([sys.executable,str(p/f'verify-{name}.py')],check=True,stdout=subprocess.DEVNULL)
proofs=[json.loads((p/(name+'-rust-proof.json')).read_text())for name in ['scalar','nested','zero']]
assert all(v['scope_mode']=='default'and v[key]==10000 for v,key in zip(proofs,['scopes_per_variant','scopes_per_method_static_variant','scopes_per_same_distinct_variant']))
assert [sum(v[key]for v in proofs)for key in ['pairs','caller_physical_disposals','native_IO','callback_entry_GC','post_Pending_gate_GC','return_GC','SDK_source_hashes','artifacts']]==[100000,200000,120000,120000,200000,100000,27,18]
assert proofs[2]['Source_completions']==80000
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=3,filtered=58,default_variants=10,scopes_per_variant=10000,pairs=100000,caller_physical_disposals=200000,native_IO=120000,Source_completions=80000,callback_entry_GC=120000,post_Pending_gate_GC=200000,return_GC=100000,SDK_source_hashes=27,actual_artifacts=18,Source_prefixes=3,exact_compositions=6,qualification='Complete selected scalar/member-recursive/zero-async-import generated Rust corpus at genuine defaults. Separate immutable SDK manifests and exact provider/Source/consumer compositions are checked per profile. Native input/ownership/cancellation/fault matrices and other workspace targets remain separately qualified; this is not full workspace, issue completion or promotion/review acceptance. GC categories distinguish callback entry from actual suspended gates and final returns; boundary counters do not measure heaps/RSS.')
(p/'rust-default-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
