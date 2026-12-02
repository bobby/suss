from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log and not a['artifacts']
assert 'future-payload-authority invalid-profiles=18 ordinary-borrow-Macro-positive-witnesses=3 public-future-support-claimed=false runtime-artifacts=0' in log
rows=re.findall(r'^future-payload-authority-input profile=(\S+) upstream-resolved-borrow=true complete-mappings=true compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M);assert len(rows)==21 and len({row[0]for row in rows})==21
expected={f'future-authority-{context}-{usage}-{kind}' for context in ['root','named','canonical']for usage in ['parameter','unused']for kind in ['direct','nested','nested-future']};positives={f'future-authority-{context}-ordinary-borrow-positive'for context in ['root','named','canonical']};assert {row[0]for row in rows}==expected|positives
for name,compiler,source,wit in rows:
 for ext,digest in [('sus',source),('wit',wit)]:assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{ext}').read_bytes()).hexdigest()==digest
 schema=(p/'public-aot-inputs'/f'{name}.wit').read_text();assert 'borrow<item>' in schema and ('future<' in schema)==(name in expected)
 if '-unused-' in name:assert 'type unused=future<' in schema and 'value:u32' in schema
rejected=re.findall(r'^future-payload-authority profile=(\S+) rejected-before-Macro=true diagnostic=(.*)$',log,re.M);assert {name for name,error in rejected}==expected and len(rejected)==18
for name,error in rejected:assert 'WIT future payloads cannot retain borrowed resource views' in error and 'Compiled macro expansion failed' not in error
for context in ['root','named','canonical']:
 m=re.search(rf'^future-payload-authority positive-context={context} actual-Macro-exception=true diagnostic=(.*)$',log,re.M);assert m and 'Compiled macro expansion failed during compiled macro invocation: Uncaught language exception' in m[1] and 'at bytes 72..80' in m[1]
module=(p/'executed-source/crates/suss-compile/src/portable/aot/future_values.rs').read_text();assert 'selected.add_world(resolve, world)' in module and 'reachable.add_type_id(resolve, payload)' in module and 'Handle::Borrow' in module
entry=(p/'executed-source/crates/suss-compile/src/portable/aot.rs').read_text();assert 'future_values::validate_selected(resolve, world)?;' in entry
assert len({row[1]for row in rows})==1
proof=dict(head=r['head'],seconds=r['seconds'],compiler=rows[0][1],passed=1,failed=0,ignored=0,filtered=0,upstream_resolved_profiles=21,borrowed_future_rejections_before_Macro=18,ordinary_borrow_actual_Macro_witnesses=3,Source_WIT_files=42,public_component_artifacts=0,qualification='Explicit retained-borrow lifetime validation before Macro for selected future parameters and unused declarations. Ordinary borrowed parameters still execute actual Macro witnesses. This does not supply readable/writable Source endpoints, canonical future transport, runtime lifetime/cancellation or full workspace/issue acceptance.')
(p/'borrow-authority-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
