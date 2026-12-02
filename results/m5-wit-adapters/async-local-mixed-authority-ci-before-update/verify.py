from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads((p/'ci-failure.json').read_text())
raw=gzip.decompress((p/'integration-1.log.gz').read_bytes())
assert hashlib.sha256(raw).hexdigest()==r['log_sha256']
for name,digest in r['sources'].items():
 assert hashlib.sha256((p/'executed-source'/name).read_bytes()).hexdigest()==digest
log=raw.decode()
assert r['checkout'] in log and r['head'] in log
assert r['failed_test'] in log
assert 'local resource declaration: user Macro ran before the invalid profile was rejected' in log
assert 'test result: FAILED. 10 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out' in log
print(json.dumps(r))
