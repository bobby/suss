from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and r['head']=='dcf894c1f8cd78156c8674e66cb730af595c0b22'
rows=re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',log);assert rows==[('1','0','0','11'),('1','0','0','4'),('1','0','0','12')]
assert 'borrowed-resource supported=true reached-Macro=true'in log
assert log.count('resource-selection supported-async-borrow=true reached-Macro=true')==3
assert log.count('resource-selection supported-async-borrow=false reached-Macro=false')==4
assert len(a['artifacts'])==1 and a['artifacts'][0]['name']=='pure'
bridge=json.loads((p/'production-source-equivalence.json').read_text());prod={k:v for k,v in r['inputs'].items()if k.startswith('crates/suss-compile/src/')and k.endswith('.rs')};assert len(prod)==231 and prod==bridge['production_inputs']
proof=dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=3,failed=0,filtered=27,ignored=0,artifacts=1,production_source_hashes_match_native_and_SDK_defaults=True,qualification='Focused test-only repair: supported incoming borrowed signatures reach deliberately throwing Macro witnesses; invalid/unsupported mappings/declarations remain rejected before Macro. Parent local async members remain unsupported and retain that diagnostic. The pure synchronous local constructor/GC/canonical drop executes. Complete final-head CI and independent review remain separate.')
(p/'phase-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
