from pathlib import Path
import gzip,json,subprocess,sys,re
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==101 and r['head']=='94f10a8b94bc733166e2437bc630c347cf96f61d'
assert re.findall(r'test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',log)==[('ok','4','0','0','0'),('FAILED','4','1','0','0')]
assert 'Export mismatch: Async export mapping does not name the selected callable path exactly once'in log
assert 'Running tests/portable_aot_wit_resource_exports.rs' not in log
assert len(a['artifacts'])==14 and not a['reported_artifacts_not_captured']
pairs=[('original','observed'),('canonical-original-validated','canonical-observed'),('mixed-original-validated','mixed-observed'),('scope-original','scope-observed'),('backing-original-validated','backing-observed'),('consumer-original-validated','consumer-observed')]
for original,observed in pairs:assert gzip.decompress((p/(observed+'.wasm.gz')).read_bytes()).startswith(gzip.decompress((p/(original+'.wasm.gz')).read_bytes()))
bridge=json.loads((p/'production-source-equivalence.json').read_text());production={k:v for k,v in r['inputs'].items() if k.startswith('crates/suss-compile/src/')and k.endswith('.rs')};assert production==bridge['production_inputs'] and len(production)==231
proof=dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=8,failed=1,filtered=0,ignored=0,completed_targets=2,unreached_targets=['portable_aot_wit_resource_exports'],artifacts=14,exact_prefixes=6,production_input_hashes_equal_separate_a46_execution=True,qualification='Actual failed command; synchronous runtime controls pass individually, but the local capability phase assertion expects a superseded unsupported-shape diagnostic. Subsequent pure-resource cases in that test and the resource-export target are unreached. No complete affected/workspace acceptance inferred.')
(p/'affected-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
