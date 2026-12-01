#!/usr/bin/env python3
from pathlib import Path
import gzip,json,hashlib
p=Path(__file__).resolve().parent
v=json.loads((p/'failure-proof.json').read_text());raw=gzip.decompress((p/'integration-3.log.gz').read_bytes());assert hashlib.sha256(raw).hexdigest()==v['log_sha256']
assert v['target_summary']in raw.decode() and 'FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out'in v['target_summary']
a=json.loads((p/'head-commit.json').read_text());b=json.loads((p/'actual-checkout-commit.json').read_text());assert a['sha']==v['head']and b['sha']==v['actual_checkout']and a['tree']['sha']==b['tree']['sha']==v['full_head_tree']==v['actual_checkout_tree']
r=json.loads((p/'run-at-capture.json').read_text());assert r['headSha']==v['head'];j=next(x for x in r['jobs']if x['databaseId']==v['job']);assert j['conclusion']=='failure'
for name,row in v['sources'].items():
 data=(p/'executed-source'/name).read_bytes();assert hashlib.sha256(data).hexdigest()==row['sha256']and hashlib.sha1(f'blob {len(data)}\0'.encode()+data).hexdigest()==row['git_blob_sha1']
s=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_resource_exports.rs').read_text();assert s.count('"Exported resource handles require call-scope ownership adapters"')==2
assert 'Unsupported feature: Portable AOT resource function adapters remain unimplemented'in raw.decode()
print(json.dumps(dict(head=v['head'],actual_checkout=v['actual_checkout'],exact_full_tree=True,failed_target_passed=1,failed_target_failed=1,sources=len(v['sources']),qualification='Verifies archived failed outcome, actual checkout/head metadata and retained source bytes. This remains a failed CI target, not workspace success.')))
