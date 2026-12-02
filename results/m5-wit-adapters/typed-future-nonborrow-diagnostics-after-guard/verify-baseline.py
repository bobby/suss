from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==101 and 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert not a['artifacts']
assert 'public-typed-future attempted=216 encoded-validated=0 refused=216 runtime-calls=0 zero-selected-async-import-export-profiles=true no-runtime-acceptance-inferred=true' in log
rows=re.findall(r'^public-typed-future profile=(\S+) selected-path=(\S+) upstream-future-nodes=(\d+) complete-mappings=true compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M);assert len(rows)==216 and len({row[0]for row in rows})==216
expected={f'future-{kind}-{context}-{direction}-nested-{nested}-async-{asynchronous}' for kind in ['unit','u32','u64','string','nested-data','nested-future','context','owner','owned-record']for context in ['root','named','canonical']for direction in ['import','export']for nested in ['false','true']for asynchronous in ['false','true']};assert {row[0]for row in rows}==expected
for name,path,nodes,compiler,source,wit in rows:
 assert int(nodes)==(2 if name.startswith('future-nested-future-')else 1)
 assert path==('run' if '-root-' in name else 'boundary#run' if '-named-' in name else 'test:typed-futures/values@1.0.0#run')
 for ext,digest in [('sus',source),('wit',wit)]:assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{ext}').read_bytes()).hexdigest()==digest
 assert f'public-typed-future refusal={name} diagnostic=' in log
refusals=re.findall(r'^public-typed-future refusal=(\S+) diagnostic=(.*)$',log,re.M);assert len(refusals)==216 and {name for name,error in refusals}==expected and all('future boundary adapters remain unimplemented' in error for name,error in refusals)
assert len({row[3]for row in rows})==1
proof=dict(head=r['head'],seconds=r['seconds'],exit_code=101,tests_failed=1,tests_passed=0,actual_public_AOT_profiles=216,upstream_graphs_resolved=216,exact_Source_WIT_files=432,expected_adapter_refusals=216,encoded_components=0,runtime_cases=0,compiler=rows[0][3],qualification='Actual preimplementation failure with resolved upstream future payload graphs and complete selected callable mappings. No successful encoding, Source typed endpoint, runtime, SDK or issue acceptance is inferred.')
(p/'baseline-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
