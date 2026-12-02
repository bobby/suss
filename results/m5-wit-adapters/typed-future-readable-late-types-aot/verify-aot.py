from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert len(a['artifacts'])==216
assert 'public-typed-future attempted=216 encoded-validated=216 refused=0 runtime-calls=0 zero-selected-async-import-export-profiles=true no-runtime-acceptance-inferred=true' in log
rows=re.findall(r'^public-typed-future profile=(\S+) selected-path=(\S+) upstream-future-nodes=(\d+) complete-mappings=true compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M);assert len(rows)==216 and len({row[0]for row in rows})==216
expected={f'future-{kind}-{context}-{direction}-nested-{nested}-async-{asynchronous}' for kind in ['unit','u32','u64','string','nested-data','nested-future','context','owner','owned-record']for context in ['root','named','canonical']for direction in ['import','export']for nested in ['false','true']for asynchronous in ['false','true']};assert {row[0]for row in rows}==expected
for name,path,nodes,compiler,source,wit in rows:
 assert int(nodes)==(2 if name.startswith('future-nested-future-')else 1)
 assert path==('run' if '-root-' in name else 'boundary#run' if '-named-' in name else 'test:typed-futures/values@1.0.0#run')
 for ext,digest in [('sus',source),('wit',wit)]:assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{ext}').read_bytes()).hexdigest()==digest
 assert any(row['name']==name+'.wasm' for row in a['artifacts'])
assert 'public-typed-future refusal=' not in log
assert len({row[3]for row in rows})==1
proof=dict(head=r['head'],seconds=r['seconds'],exit_code=0,tests_failed=0,tests_passed=1,actual_public_AOT_profiles=216,upstream_graphs_resolved=216,exact_Source_WIT_files=432,expected_adapter_refusals=0,encoded_components=216,runtime_cases=0,compiler=rows[0][3],qualification='Actual public file-AOT compilation and validation of all216 selected profiles. Encoding/validation does not prove program runtime, endpoint ownership, Source read/write APIs, SDK interoperability, stress or issue acceptance.')
(p/'aot-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
