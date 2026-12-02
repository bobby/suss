from pathlib import Path
import gzip,hashlib,json,re
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());raw=gzip.decompress((p/'command.log.gz').read_bytes());assert hashlib.sha256(raw).hexdigest()==r['log_sha256']
assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'] and len(r['inputs'])==5239
for rel in a['executed_sources']:assert hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==r['inputs'][rel]
log=raw.decode();assert '3 passed; 0 failed; 0 ignored; 0 measured; 59 filtered' in log and '1 passed; 0 failed; 0 ignored; 0 measured; 15 filtered' in log
for text in ['async-owned-pre-macro cases=16 supported-effect-witnesses=5','export-mapping-negative-cases=16 positive-macro-witnesses=3','export-mapping-positive=unused-local-resource-aliases runtime-execution=false','async-owned-supported-Macro-witness=local-exported-resource runtime-execution=false']:assert text in log
assert log.count('unmapped local')>=2
for rel in ['crates/suss-compile/tests/support/export_mapping_checks.rs','crates/suss-compile/tests/support/async_owned_authority.rs']:assert rel in a['executed_sources']
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and not a['artifacts']
print(json.dumps(dict(head=r['head'],seconds=r['seconds'],focused_passes=4,filtered=74,negative_cases=32,positive_witnesses=8,source_snapshots=len(a['executed_sources']),production_compiler_unchanged=True,qualification='Compiler-phase focused evidence only, not complete targets/runtime/workspace acceptance.')))
