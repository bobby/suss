import gzip,hashlib,json,re,subprocess,sys
from pathlib import Path
pr,run_id,head,output=sys.argv[1:]
out=Path(output);out.mkdir(parents=True,exist_ok=True)
def gh(*args):return json.loads(subprocess.check_output(['gh',*args],text=True))
run=gh('run','view',run_id,'--json','headSha,status,conclusion,jobs,url')
assert run['headSha']==head
job=next(j for j in run['jobs'] if j['name']=='foundation')
assert job['status']=='completed' and job['conclusion']=='success'
required={'Verify upstream inventory and scanner','Reproduce and execute versioned bootstrap without Java','Test libraries, binaries, examples and documentation'}
assert all(s['status']=='completed' and s['conclusion']=='success' for s in job['steps'] if s['name'] in required)
assert required <= {s['name'] for s in job['steps']}
file=out/'foundation.log'
if not file.exists():file.write_bytes(subprocess.check_output(['gh','api','--allow-escape-sequences',f"repos/bobby/suss/actions/jobs/{job['databaseId']}/logs"]))
raw=file.read_bytes();text=re.sub(r'\x1b\[[0-?]*[ -/]*[@-~]','',raw.decode('utf-8-sig'));lines=text.splitlines()
checkout=None
for i,line in enumerate(lines):
 if 'git log -1 --format=%H' in line:
  for candidate in lines[i+1:i+4]:
   m=re.search(r'\b([a-f0-9]{40})\s*$',candidate)
   if m:checkout=m[1];break
assert checkout
actual=gh('api',f'repos/bobby/suss/git/commits/{checkout}')['tree']['sha']
expected=subprocess.check_output(['git','rev-parse',head+'^{tree}'],text=True).strip();assert actual==expected
rows=[tuple(map(int,m.groups())) for line in lines if (m:=re.search(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',line))]
assert rows and all(failed==filtered==0 for passed,failed,ignored,filtered in rows)
bootstrap=[]
for i,line in enumerate(lines):
 if 'Running tests/compiled_bootstrap.rs' in line:
  summary=next(line for line in lines[i+1:] if 'test result:' in line)
  assert 'ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered' in summary
  bootstrap.append(summary)
assert len(bootstrap)==1 and 'scripts/verify-bootstrap.sh' in text
script=subprocess.check_output(['git','show',head+':scripts/verify-bootstrap.sh'])
assert b'set -eu' in script and b'command -v java' in script and b'command -v node' in script and b'cmp ' in script and b'verify_bootstrap_identity.py' in script
(out/'foundation.log.gz').write_bytes(gzip.compress(raw,mtime=0))
(out/'verified-bootstrap-script.sh').write_bytes(script)
proof=dict(pr=int(pr),head=head,run=int(run_id),job=job['databaseId'],job_success=True,
 actual_checkout=checkout,actual_tree=actual,expected_head_tree=expected,exact_complete_head_tree=True,
 log_sha256=hashlib.sha256(raw).hexdigest(),bootstrap_script_sha256=hashlib.sha256(script).hexdigest(),
 passed=sum(r[0] for r in rows),failed=sum(r[1] for r in rows),existing_ignored=sum(r[2] for r in rows),filtered=sum(r[3] for r in rows),
 bootstrap_summary=bootstrap[0],successful_steps=sorted(required),complete_workspace=False,
 qualification='Completed foundation only. Source-exact successful script requires Java/Node absent, reproduces runtime/macro wasm/edn twice, compares artifacts, verifies identity and executes4bootstrap tests. Integration partitions/final aggregate remain separate; this is not full workspace or promotion acceptance. No Cargo/JIT/source mutation performed.')
(out/'foundation-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
print(json.dumps(proof))
