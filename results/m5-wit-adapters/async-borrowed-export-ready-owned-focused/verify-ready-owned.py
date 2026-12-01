from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert re.search(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out',log)
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
scope_args=[v for v in r['command']if v.startswith('SUSS_ASYNC_INCOMING_READY_OWN_SCOPES=')]
if scope_args:
 assert scope_args==['SUSS_ASYNC_INCOMING_READY_OWN_SCOPES=16'];n=16;genuine=False
else:
 assert any(r['command'][i:i+2]==['-u','SUSS_ASYNC_INCOMING_READY_OWN_SCOPES']for i in range(len(r['command'])-1))
 obs=json.loads((p/'live-default-process-observation.json').read_text())
 assert obs['head']==r['head'] and obs['live_process']['scope_overrides']=={} and obs['live_process']['cgroup']==r['cgroup']
 assert obs['live_process']['argv'][1:]==['async_borrowed_exports::lifetimes::ready_owned::','--test-threads=2','--nocapture']
 n=10000;genuine=True
rows=re.findall(r'^incoming-ready-owned-result observed=(false|true) scopes=(\d+) pairs=(\d+) native-operations=(\d+) backing-drops=(\d+) owning-results-ready-before-control=true incoming-scopes-live-while-Ready=true claim-and-cancel-alternate=true sibling-Pending-through-target-retirement=true caller-backing-disposed-after-scope-retirement=true late-claim-rejected-before-native=true expired-incoming-rejected-before-native=true checked-Pending-GC=(\d+) checked-return-GC=(\d+) live=0 native-slots<=4$',log,re.M)
assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
for observed,*fields in rows:assert list(map(int,fields))==[n,n,2*n,4*n,2*n,n]
ready=re.findall(r'^incoming-ready-owned-result-ready scope=(\d+) cancel=(true|false) lease-rows=2 pending-operations=1$',log,re.M)
retired=re.findall(r'^incoming-ready-owned-result-target-retired scope=(\d+) cancel=(true|false) lease-rows=1$',log,re.M)
expected=[(str(i),'true'if i%2==0 else'false')for i in range(n)]
assert ready==retired==expected
source=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_ready_owned.rs').read_text()
program=re.search(r'const SOURCE: &str = r#"(.*?)"#;',source,re.S)[1];wit=re.search(r'const API: &str = r#"(.*?)"#;',source,re.S)[1]
aot=re.findall(r'^public-file-aot incoming-ready-owned-result upstream-AsyncMethod=1 implicit-borrow-self=true incoming-async-borrowed=2 complete-mappings=true selected-paths=\[.*?\] compiler-source-sha256=([a-f0-9]{64}) Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64})$',log,re.M)
assert aot==[(a['compiler'][0],hashlib.sha256(program.encode()).hexdigest(),hashlib.sha256(wit.encode()).hexdigest())]
compact=lambda s:re.sub(r'\s+','',s)
for text in ['Resource::<HostCounter>::new_borrow(reps[0])','Resource::<HostCounter>::new_borrow(reps[1])','drop(store);','assert_eq!(canonical,donated,','retained.call_concurrent(accessor,(1,)).await?.0==Err("expired".into())','retained.call_concurrent(accessor,(2,)).await?.0==Ok(sibling_receiver)','s.starts[&10] == expected[0]','s.starts[&20] == expected[1]']:
 assert compact(text)in compact(source),text
assert '(suss.resource/close! owner)'in program # Explicitly attempted and rejected while borrowed.
assert '(await (suss.resource/await-borrows owner))'not in program
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),genuine_defaults=genuine,scopes_per_variant=n,variants=2,pairs=2*n,native_operations=4*n,physical_backing_drops=8*n,callee_canonical_owned_donor_drops=4*n,caller_explicit_backing_drops=4*n,Source_claim_cases=n,Source_cancel_cases=n,measured_Ready_unclaimed_rows=n,post_Pending_GC=4*n,return_GC=2*n,artifacts=2,exact_prefixes=1,qualification='Actual incoming async borrowed scopes coexist with a nested owning result Ready/unclaimed. Original/observed Native callers preserve physical identity; ownership-result claim/cancel, active/expired views, no-inline control, duplicate no-op, caller-only disposal and separate Pending sibling are checked. This test does not by itself certify canonical event6/ACK, independent SDK, other profiles, complete workspace or promotion/review acceptance; existing evidence retains its own qualifiers.')
(p/'incoming-ready-owned-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
