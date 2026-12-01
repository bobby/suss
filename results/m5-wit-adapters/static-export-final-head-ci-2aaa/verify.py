"""Audit retained full parent CI without builds, GitHub access or guest execution."""
from pathlib import Path
import gzip,hashlib,json,re
p=Path(__file__).resolve().parent
read=lambda name:json.loads((p/name).read_text())
sha=lambda raw:hashlib.sha256(raw).hexdigest()
r=read('run.json');proof=read('source-and-log-proof.json');meta=read('metadata.json');bridge=read('metadata-source-equivalence.json');audit=read('actual-harness-audit.json');foundation=read('foundation-proof.json');plan=read('completed-ci-plan-audit.json')
assert r['headSha']==proof['head']==audit['head']==foundation['head']==bridge['current_head']
assert r['status']=='completed' and r['conclusion']=='success' and len(r['jobs'])==10
assert {j['name'] for j in r['jobs']}=={'foundation','test'}|{f'integration ({i})' for i in range(8)}
assert all(j['status']=='completed' and j['conclusion']=='success' for j in r['jobs'])
head=read('audited-head-commit.json');checkout=read('actual-checkout-commit.json')
assert head['sha']==proof['head'] and checkout['sha']==proof['actual_checkout']
assert head['tree']['sha']==checkout['tree']['sha']==proof['actual_tree']==proof['expected_head_tree']
assert sha((p/'metadata.json').read_bytes())==bridge['metadata_sha256']
assert sha((p/'verified-bootstrap-script.sh').read_bytes())==foundation['bootstrap_script_sha256']
logs={}
for row in proof['jobs']:
 name=row['job'];file=name.replace(' (','-').replace(')','')+'.log.gz';raw=gzip.decompress((p/file).read_bytes());assert sha(raw)==row['log_sha256'];s=re.sub(r'\x1b\[[0-?]*[ -/]*[@-~]','',raw.decode('utf-8-sig'));logs[name]=s
 if name!='test':assert proof['actual_checkout'] in s and row['checkout']==proof['actual_checkout']
expected={(pkg['name'],target['name']) for pkg in meta['packages'] if pkg['id'] in meta['workspace_members'] for target in pkg['targets'] if 'test' in target['kind']}
actual=[];results=[]
for part in plan['completed_partitions']:
 s=logs[part['job']];pairs=[(m[2],m[1]) for m in re.finditer(r'Running tests/(\w+)\.rs \(.*?target/debug/build/([^/]+)/[^/]+/out/',s)];assert sorted(pairs)==sorted(tuple(x) for x in part['plan']['targets']);actual.extend(pairs)
 for m in re.finditer(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',s):results.append(tuple(map(int,m.groups())))
assert len(actual)==len(set(actual))==len(expected)==len(results)==410 and set(actual)==expected
assert all(x[1]==0 and x[3]==0 for x in results)
assert sum(x[0] for x in results)==audit['passed']==2650 and sum(x[2] for x in results)==audit['existing_ignored']==14
rows=[tuple(map(int,m.groups())) for m in re.finditer(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',logs['foundation'])]
assert sum(x[0] for x in rows)==355 and sum(x[2] for x in rows)==2 and all(x[1]==x[3]==0 for x in rows)
assert '4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in logs['foundation']
print(json.dumps(dict(head=proof['head'],run=r['id'] if 'id' in r else audit['run'],complete_integration_harnesses=410,passed=2650,existing_ignored=14,foundation_passed=355,foundation_existing_ignored=2,all_ten_jobs_succeeded=True,exact_complete_checkout_tree=True,qualification='Retained primary commit/tree payloads, raw logs, complete plans/actual harnesses and bootstrap script match the audited parent. This is not descendant acceptance or a new runtime execution. Independent review report is retained separately.')))

review=read('independent-review-proof.json')
assert review['head']==proof['head'] and review['no_outstanding_findings'] and review['evidence_attribution_correction_resolved']
assert sha((p/'independent-review.md').read_bytes())==review['report_sha256']
