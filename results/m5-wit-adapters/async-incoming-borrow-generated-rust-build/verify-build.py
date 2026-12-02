#!/usr/bin/env python3
from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));m=json.loads((p/'build-manifest.json').read_text())
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert len(m['source_hashes'])==9
for name,expected in m['source_hashes'].items():
 rel='tests/fixtures/wit-incoming-borrow-rust/'+name
 assert r['inputs'][rel]==expected
 assert hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==expected
for name in ['provider','consumer']:
 for suffix,kind in [('.wasm','component'),('.core.wasm','core')]:
  data=gzip.decompress((p/(name+suffix+'.gz')).read_bytes())
  assert len(data)==m[name][kind+'_bytes']
  assert hashlib.sha256(data).hexdigest()==m[name][kind+'_sha256']
  assert data[:8]==(b'\x00asm\x0d\x00\x01\x00' if kind=='component' else b'\x00asm\x01\x00\x00\x00')
print(json.dumps(dict(exit_code=0,head=r['head'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),actual_core_modules=2,actual_components=2,qualification='Locked build and componentization bytes/source verified; no runtime case executes in this command.')))
