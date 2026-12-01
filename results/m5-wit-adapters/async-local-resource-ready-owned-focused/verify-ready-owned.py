from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert re.search(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out',log)
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
scope_args=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_READY_OWN_SCOPES=')]
if scope_args:
 assert scope_args==['SUSS_ASYNC_LOCAL_READY_OWN_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_LOCAL_READY_OWN_SCOPES']for i in range(len(r['command'])-1))
 obs=json.loads((p/'live-default-process-observation.json').read_text())
 assert obs['head']==r['head'] and obs['live_process']['scope_overrides']=={} and obs['live_process']['cgroup']==r['cgroup']
 assert obs['live_process']['argv'][1:]==['lifetimes::ready_owned::','--test-threads=2','--nocapture']
 n=10000;genuine=True
rows=re.findall(r'^local-ready-owned-result observed=(false|true) scopes=(\d+) pairs=(\d+) native-operations=(\d+) backing-drops=(\d+) owning-results-ready-before-control=true incoming-scopes-live-while-Ready=true claim-and-cancel-alternate=true sibling-Pending-through-target-retirement=true caller-backing-disposed-after-scope-retirement=true late-claim-rejected-before-native=true expired-incoming-rejected-before-native=true checked-Pending-GC=(\d+) checked-return-GC=(\d+) live=0 native-slots<=4$',log,re.M)
assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
for observed,*fields in rows:assert list(map(int,fields))==[n,n,2*n,4*n,2*n,n]
ready=re.findall(r'^local-ready-owned-result-ready scope=(\d+) cancel=(true|false) lease-rows=2 pending-operations=1$',log,re.M)
retired=re.findall(r'^local-ready-owned-result-target-retired scope=(\d+) cancel=(true|false) lease-rows=1$',log,re.M)
expected=[(str(i),'true'if i%2==0 else'false')for i in range(n)]
assert ready==retired==expected
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_ready_owned.rs').read_text()
program=re.search(r'const SOURCE: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot local-ready-owned imported-types=1 local-types=1 complete-mappings=true async-methods=3 compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M)
assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['caller_a.resource_drop_concurrent(accessor).await?', 'caller_b.resource_drop_concurrent(accessor).await?', 'drop(store);', 'assert_eq!(canonical,ids,', 'assert_eq!(s.source_drops,[receiver,sibling_receiver])', 'retained.call_concurrent(accessor,(1,)).await?.0==Err("expired".into())', 'retained.call_concurrent(accessor,(2,)).await?.0==Ok(sibling_receiver)', 's.starts[&10] == expected[0]', 's.starts[&20] == expected[1]', '("resource-stats",2)', '"async-retirement-stats-2"']:
 if text=='"async-retirement-stats-2"':text='"async-retirement-stats-2"'
 assert compact(text)in compact(source),text
assert '(suss.resource/close! view)'in program
assert '(await (suss.resource/await-borrows owner))'in program
assert '(identical? before (suss.resource/state view))'in program
assert '(defn destroy [state] (suss.resource/close! (:owner state)) (host/dropped (:value state)))'in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),genuine_defaults=genuine,scopes_per_variant=n,variants=2,pairs=2*n,native_operations=4*n,physical_backing_drops=8*n,callee_canonical_owned_donor_drops=4*n,Source_local_destructors=4*n,Source_destructor_canonical_imported_backing_drops=4*n,Source_claim_cases=n,Source_cancel_cases=n,measured_Ready_unclaimed_rows=n,post_Pending_GC=4*n,return_GC=2*n,artifacts=2,exact_prefixes=1,qualification='Actual Source-local incoming borrowed scopes coexist with a nested imported owning result Ready/unclaimed. Source state map and physical imported backing identity remain live through cleanup. Original/observed Native callers destroy their local owners after scope retirement; real Source destructors canonically close imported backing. Ownership-result claim/cancel, active/expired views, no-inline control, duplicate no-op and separate Pending sibling are checked. This test does not by itself certify canonical event6/ACK, independent SDK, other profiles, complete workspace or promotion/review acceptance; existing evidence retains its own qualifiers.')
(p/'local-ready-owned-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
