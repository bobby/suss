"""Verify the retained interrupted CI receipt; execute no tests or guest."""
from pathlib import Path
import gzip,json,hashlib
p=Path(__file__).resolve().parent
a=json.loads((p/'timeout-proof.json').read_text())
r=json.loads((p/'run.json').read_text())
annotations=json.loads((p/'annotations.json').read_text())
assert r['headSha']==a['head'] and r['status']=='completed' and r['conclusion']=='cancelled'
assert hashlib.sha256(gzip.decompress((p/'integration-5.log.gz').read_bytes())).hexdigest()==a['log_sha256']
assert sum(j['conclusion']=='success' for j in r['jobs'])==8
assert any('exceeded the maximum execution time of 2h0m0s' in x['message'] for x in annotations)
for rel,sha in a['sources'].items():
 assert hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==sha
assert not a['completed_workspace']
print(json.dumps(dict(pr=a['pr'],run=a['run'],complete_workspace=False,qualification='Actual timeout remains incomplete. Byte/source/job receipts verified; no guest, test retry or success inferred.')))
