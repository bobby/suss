from pathlib import Path
import gzip,json,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));m=json.loads((p/'sdk-manifest.json').read_text());assert r['exit_code']==0 and r['complete']and not r['changed_inputs']
for name,sha in m['source_hashes'].items():
 rel='tests/fixtures/wit-async-local-rust/'+name;assert r['inputs'][rel]==sha==hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()
for name,key in [('consumer.core.wasm','core'),('consumer.wasm','component')]:
 data=gzip.decompress((p/(name+'.gz')).read_bytes());assert len(data)==m['consumer'][key+'_bytes']and hashlib.sha256(data).hexdigest()==m['consumer'][key+'_sha256']
name='crates/suss-compile/examples/wit_interop_componentize.rs';assert hashlib.sha256((p/'executed-source'/name).read_bytes()).hexdigest()==r['inputs'][name]
print(json.dumps(dict(head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),locked_build=True,standard_validated_componentization=True,SDK_source_hashes=len(m['source_hashes']),component_bytes=m['consumer']['component_bytes'],runtime_cases=0,qualification='Actual pinned independent Rust caller build only. No Rust resource provider or Source lifetime/runtime acceptance inferred.')))
