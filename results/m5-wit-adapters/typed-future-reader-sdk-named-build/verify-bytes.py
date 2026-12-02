from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text())
assert r['complete'] and r['head_unchanged'] and not r['changed_inputs']
assert r['head']==a['head'] and r['exit_code']==a['exit_code']
assert hashlib.sha256(gzip.decompress((p/'command.log.gz').read_bytes())).hexdigest()==r['log_sha256']
for rel in a['executed_sources']:
 assert hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==r['inputs'][rel],rel
for row in a['artifacts']:
 data=gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())
 assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256']
if a['build_manifest_present']:
 manifest=json.loads((p/'build-manifest.json').read_text())
 prefixes=[prefix for prefix in ['tests/fixtures/wit-error-context-controls/','tests/fixtures/wit-error-context-composites/','tests/fixtures/wit-error-context-retained-inputs/','tests/fixtures/wit-future-controls/','tests/fixtures/wit-future-reader-rust/'] if all(r['inputs'].get(prefix+rel)==digest for rel,digest in manifest['source_hashes'].items())]
 assert len(prefixes)==1,prefixes
print(json.dumps(dict(head=r['head'],exit_code=r['exit_code'],sources=len(a['executed_sources']),artifacts=len(a['artifacts']),qualification='Checks actual retained receipt/source/SDK/artifact bytes only. Build, validation, runtime profiles and Suss acceptance retain separate scopes.')))
