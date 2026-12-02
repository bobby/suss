from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0
expected={'portable_aot_wit_future_authority':1,'portable_aot_wit_future_sdk_control':1,'portable_aot_wit_interface_imports':10,'toolchain_profile':11}
actual={}
for part in log.split('     Running tests/')[1:]:
 name=part.split('.rs',1)[0];m=re.search(r'test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;',part);assert m,name
 actual[name]=int(m[1])
assert actual==expected,actual
assert 'interface-authority negative-cases=6 supported-borrow-or-future-Macro-witnesses=4 program-runtime-execution=false' in log
for i in range(4):assert f'interface-authority positive-profile={i} actual-Macro-exception=true' in log
pairs=re.findall(r'interface-authority-input profile=(\S+) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})',log);assert len(pairs)==10
for name,source,wit in pairs:
 for suffix,digest in [('sus',source),('wit',wit)]:assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{suffix}').read_bytes()).hexdigest()==digest
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())for row in a['artifacts']};assert len(blobs)==5
for i in range(4):
 name=f'future-convenience-{i}';m=re.search(rf'future-convenience profile={name} Source-sha256=([a-f0-9]{{64}}) WIT-sha256=([a-f0-9]{{64}}) component-sha256=([a-f0-9]{{64}}) validated=true program-runtime-cases=0',log);assert m
 for suffix,digest in zip(['sus','wit'],m.groups()[:2]):assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{suffix}').read_bytes()).hexdigest()==digest
 assert hashlib.sha256(blobs[f'{name}.wasm']).hexdigest()==m[3]
assert 'future-payload-authority invalid-profiles=18 ordinary-borrow-positive-Macro-witnesses=3' in log or len(re.findall(r'future-payload-authority profile=\S+ rejected-before-Macro=true',log))==18
proof={'head':r['head'],'seconds':r['seconds'],'actual_full_targets':actual,'passed':sum(actual.values()),'negative_selected_phase_profiles':6,'supported_actual_Macro_witnesses':4,'retained_borrow_rejections':18,'ordinary_borrow_Macro_witnesses':3,'convenience_future_validated_artifacts':4,'convenience_future_program_runtime_cases':0,'artifacts':5,'qualification':'All four named complete targets actually passed without filtered/ignored tests. Phase witnesses and actual compile/validation are distinguished from program runtime; unrelated interface/SDK/toolchain runtime controls are existing executed regressions, not full future endpoint or workspace acceptance.'}
(p/'phase-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
