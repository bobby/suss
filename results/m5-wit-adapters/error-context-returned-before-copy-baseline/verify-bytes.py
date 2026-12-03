from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'artifact-identities.json').read_text())
assert r['complete'] and r['head_unchanged'] and not r['changed_inputs']
assert hashlib.sha256(gzip.decompress((p/'command.log.gz').read_bytes())).hexdigest()==r['log_sha256']
assert r['head']==a['head'] and r['exit_code']==a['exit_code']
for name in a['executed_sources']:
 assert hashlib.sha256((p/'executed-source'/name).read_bytes()).hexdigest()==r['inputs'][name],name
for row in a['public_aot_input_files']:
 data=(p/'public-aot-inputs'/row['name']).read_bytes()
 assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256']
for row in a['public_aot_profiles']:
 name=f"{row['kind']}-{row['context']}-{row['shape']}-async-{row['asynchronous']}"
 for suffix,key in [('sus','source_sha256'),('wit','wit_sha256')]:
  assert hashlib.sha256((p/'public-aot-inputs'/f'{name}.{suffix}').read_bytes()).hexdigest()==row[key]
for row in a['artifacts']:
 data=gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())
 assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256']
print(json.dumps(dict(head=r['head'],exit_code=r['exit_code'],sources=len(a['executed_sources']),attempted_Source_WIT_files=len(a['public_aot_input_files']),printed_profiles=len(a['public_aot_profiles']),artifacts=len(a['artifacts']),qualification='Verifies actual retained receipt/source/attempted-input/artifact bytes only; no guest/build execution or complete baseline/issue acceptance is inferred.')))
