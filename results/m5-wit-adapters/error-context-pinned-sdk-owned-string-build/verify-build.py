from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());m=json.loads((p/'build-manifest.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete']and r['exit_code']==0 and r['head_unchanged']and not r['changed_inputs']
assert set(m['artifacts'])=={'provider','consumer'} and len(m['source_hashes'])==13 and len(a['artifacts'])==4
rows={row['name']:row for row in a['artifacts']}
for role,metadata in m['artifacts'].items():
 for suffix,key in [('core.wasm','core'),('wasm','component')]:
  row=rows[role+'.'+suffix];assert row['bytes']==metadata[key+'_bytes']and row['sha256']==metadata[key+'_sha256']
assert len(re.findall(r'validated independent Rust component: \d+ bytes',log))==2
assert len(re.findall(r'"execute": \["cargo", "run", "--profile", "test", "--locked"',log))==2
assert '"execute": ["cargo", "build", "--locked"'in log
base=p/'executed-source/tests/fixtures/wit-error-context-controls'
for name,digest in m['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==digest
licenses=json.loads((base/'license-provenance.json').read_text())
for row in licenses['licenses']:assert hashlib.sha256((base/'licenses'/row['name']).read_bytes()).hexdigest()==row['sha256']
source=(p/'executed-source/crates/suss-compile/examples/wit_interop_componentize.rs').read_text()
for marker in ['ComponentEncoder::default()','.validate(true)','Validator::new_with_features','WasmFeatures::all()','.validate_all(&component)']:assert marker in source
proof=dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),SDK_source_hashes=13,exact_upstream_licenses=3,components=m['artifacts'],standard_componentizations=2,compositions=0,program_runtime_cases=0,qualification='Actual locked SDK Rust build and validated standard components only, with exact source/core/component/license identities. Neither component contains Suss; separate raw runtime captures establish positive and unsupported SDK routes. No runtime acceptance is inferred here.')
(p/'sdk-build-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
