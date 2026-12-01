#!/usr/bin/env python3
from pathlib import Path
import json,gzip,hashlib
p=Path(__file__).resolve().parent;a=json.loads((p/'failure-proof.json').read_text());raw=gzip.decompress((p/'integration-6.log.gz').read_bytes());assert hashlib.sha256(raw).hexdigest()==a['log_sha256']
h=json.loads((p/'head-commit.json').read_text());c=json.loads((p/'actual-checkout-commit.json').read_text());assert h['sha']==a['head'] and c['sha']==a['actual_checkout'];assert h['tree']['sha']==c['tree']['sha']==a['full_head_tree']==a['actual_checkout_tree']
for name,row in a['sources'].items():
 data=(p/'executed-source'/name).read_bytes();assert hashlib.sha256(data).hexdigest()==row['sha256'];assert hashlib.sha1(f'blob {len(data)}\0'.encode()+data).hexdigest()==row['git_blob_sha1']
s=raw.decode('utf-8-sig');assert 'test result: FAILED. 10 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out' in s;assert 'expected qualified "resource" diagnostic: Semantic error: Async import mappings must name every selected callable path exactly once' in s
run=json.loads((p/'run-at-capture.json').read_text());assert run['headSha']==a['head'];job=next(j for j in run['jobs']if j['databaseId']==a['job']);assert job['conclusion']=='failure'
print(json.dumps(dict(head=a['head'],exact_checkout_tree=True,actual_failed_target='10 passed; 1 failed',source_files=len(a['sources']),qualification='Actual failed partition/target only; not whole workspace success.')))
