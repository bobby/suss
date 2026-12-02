from pathlib import Path
import json,gzip,hashlib
p=Path(__file__).resolve().parent;r=json.loads((p/'ci-failure.json').read_text())
for row in r['logs']:
 raw=gzip.decompress((p/row['log']).read_bytes());assert hashlib.sha256(raw).hexdigest()==row['sha256'];assert row['checkout']in raw.decode()and r['head']in raw.decode()
for name,digest in r['sources'].items():assert hashlib.sha256((p/'executed-source'/name).read_bytes()).hexdigest()==digest
print(json.dumps(r))
