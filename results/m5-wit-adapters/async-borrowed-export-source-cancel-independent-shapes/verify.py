#!/usr/bin/env python3
"""Verify retained bytes against the actual receipt; execute no guest or build."""
from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'artifact-identities.json').read_text())
assert r['complete'] and r['head_unchanged'] and not r['changed_inputs']
assert hashlib.sha256(gzip.decompress((p/'command.log.gz').read_bytes())).hexdigest()==r['log_sha256']
assert r['exit_code']==a['exit_code'] and r['head']==a['head']
for name in a['executed_sources']:
    assert hashlib.sha256((p/'executed-source'/name).read_bytes()).hexdigest()==r['inputs'][name],name
blobs={}
for row in a['artifacts']:
    raw=gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes())
    assert len(raw)==row['bytes'] and hashlib.sha256(raw).hexdigest()==row['sha256']
    blobs[row['name']]=raw
for row in a['observer_prefixes']:
    assert blobs[row['observed']].startswith(blobs[row['base']])
print(json.dumps(dict(exit_code=r['exit_code'],head=r['head'],sources=len(a['executed_sources']),artifacts=len(blobs),prefixes=len(a['observer_prefixes']),qualification='Verifies bytes and the enumerated initial input snapshot only. Read the per-run README for failed/unreached commands, post-launch additions and scope limits; byte identity is not runtime or workspace acceptance.')))
