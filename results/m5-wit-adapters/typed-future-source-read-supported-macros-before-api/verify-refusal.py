from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==101 and not a['artifacts'] and len(a['public_aot_input_files'])==2
assert 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert 'Unresolved Runtime name suss.wit.future/read at bytes 86..153' in log
assert 'Unresolved Runtime name suss.async/future' not in log
saved=p/'executed-source/crates/suss-compile/tests/portable_aot_wit_future_reads.rs';test=saved.read_text()
for const,suffix in [('SOURCE','sus'),('WIT','wit')]:
 m=re.search(r'const '+const+r': &str =\s*(".*?");',test,re.S);assert m
 data=json.loads(m[1]).encode();assert (p/'public-aot-inputs'/f'typed-future-source-read.{suffix}').read_bytes()==data
assert '(:require-macros [suss.async :refer [future await]])' in (p/'public-aot-inputs/typed-future-source-read.sus').read_text()
assert 'upstream-future-u64=true zero-selected-imports=true complete-export-mapping=true' in log
proof={'head':r['head'],'seconds':r['seconds'],'failed_tests':1,'passed_tests':0,'public_file_AOT_attempted':True,'upstream_resolved_future_payload':'u64','selected_imports':0,'actual_diagnostic':'Unresolved Runtime name suss.wit.future/read','actual_Native_or_Source_program_runtime_cases':0,'artifacts':0,'qualification':'Actual missing Source payload-read API after valid type/mapping/async Macro setup. Prepared Native producer/Pending/GC code is unreached and proves no endpoint behavior. Not completed issue or workspace acceptance.'}
(p/'refusal-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
