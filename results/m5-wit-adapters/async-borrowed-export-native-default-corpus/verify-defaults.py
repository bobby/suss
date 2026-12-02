#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert not any('SCOPES='in v for v in r['command'])
observation=json.loads((p/'native-process-observation.json').read_text())
assert observation['scope_environment']=={} and observation['scope_env_setters_in_selected_harness_sources'] is False
assert observation['head_at_observation']==r['head'] and observation['cgroup']==r['cgroup']
assert observation['actual_argv'][1:]==['async_borrowed_exports::','--skip','async_borrowed_exports::generated_rust::','--test-threads=2','--nocapture']
assert r['command'].count('async_borrowed_exports::')==1 and r['command'].count('async_borrowed_exports::generated_rust::')==1 and '--skip'in r['command']
tests=re.findall(r'^test (async_borrowed_exports::[A-Za-z0-9_:]+) \.\.\. ok$',log,re.M)
assert len(tests)==len(set(tests))==11 and not any('::generated_rust::'in t for t in tests)
assert len(a['artifacts'])==50 and len(a['observer_prefixes'])==18
assert len([v for v in a['artifacts']if v['name'].startswith('incoming-borrow-probe-')])==8
for label in ['arguments', 'faults', 'canonical', 'own-result', 'source-cancel', 'methods', 'nested', 'no-imports']:
 subprocess.run([sys.executable,str(p/f'verify-{label}.py')],check=True,stdout=subprocess.DEVNULL)

methods=json.loads((p/'method-proof.json').read_text());nested=json.loads((p/'nested-proof.json').read_text());noimports=json.loads((p/'no-imports-proof.json').read_text());cancel=json.loads((p/'cancel-proof.json').read_text())
assert all(v['scopes_per_variant']==10000 for v in [methods,nested,noimports,cancel])
assert methods['scope_mode']==nested['scope_mode']==noimports['scope_mode']==cancel['scope_mode']=='default'
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),native_tests=11,filtered_other_tests=50,stress_variants=18,scopes_per_variant=10000,total_stress_scope_pairs=180000,stress_caller_disposals=360000,stress_native_IO=330000,stress_Source_completions=40000,stress_awaited_cleanup=10000,fixed_argument_rows=18,fixed_canonical_cases=16,fixed_Ready_unclaimed_cases=4,fixed_own_result_positive=2,fixed_own_result_negative_Stores=4,fixed_native_VM_failed_Stores=10,artifacts=50,exact_Source_prefixes=18,qualification='Complete selected native incoming-borrow corpus at real unmodified defaults. Stress totals exclude fixed argument/canonical/own-result/fault matrices. Each profile proof reconstructs its actual counters, guard, allocator, VM patch or composition; original failed commands stay separately qualified. Three independent Rust tests and all other harnesses are explicitly excluded, so this is not complete workspace, issue completion or promotion acceptance.')
(p/'native-default-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
