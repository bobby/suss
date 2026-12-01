import gzip,hashlib,json,re,sys
from pathlib import Path
root=Path(__file__).resolve().parents[2];label=sys.argv[1]
out=root/'target/probe/m5-async-resource-static-exports/results/m5-wit-adapters'/label
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()))
raw=gzip.decompress((out/'command.log.gz').read_bytes());assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode()
assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged']
assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 26 filtered' in log
rows=re.findall(r'static-export-arguments-row canonical=(true|false) observed=(true|false) case=(\d+) export=(\d) rejected-before-native=true preserved-earlier-owners=true exact-physical-result=true source-order-if-case12=true source-throw-order-if-case14=true',log)
expected={(a,b,c,d) for a in ['true','false'] for b in ['true','false'] for c in range(15) for d in range(2)}
assert len(rows)==120
source_path='crates/suss-compile/tests/support/async_resource_static_export_nested.rs'
source=(out/'executed-source'/source_path).read_text()
assert 'let cases = 15;' in source and '2 * cases' in source
assert 'let row = scope % cases;' in source
assert 'let run = runs[(scope / if arguments { cases } else { 4 }) % 2];' in source
assert 'fn async_resource_static_exports_nested_arguments_reject_before_owner_handoff() {\n    check_corpus(true);' in source
# The captured program routes using15, but its stdout still prints scope/14.
# Preserve the incorrect raw field; derive actual routes from the exact executed
# loop and logged per-configuration scope order rather than rewriting raw data.
assert '(scope / 14) % 2' in source
routes=[];mismatches=[]
for a in ['true','false']:
 for b in ['true','false']:
  group=[row for row in rows if row[:2]==(a,b)]
  assert len(group)==30 and [int(row[2]) for row in group]==list(range(15))*2
  for scope,(_,_,case,printed) in enumerate(group):
   actual=(scope//15)%2
   assert int(printed)==(scope//14)%2
   routes.append((a,b,int(case),actual))
   if int(printed)!=actual:mismatches.append(dict(canonical=a,observed=b,scope=scope,case=int(case),printed_export=int(printed),actual_export_from_executed_loop=actual))
assert set(routes)==expected and len(mismatches)==12
summaries=re.findall(r'static-export-arguments canonical=(true|false) observed=(true|false) scopes=(\d+) physical-backings=(\d+) shapes=pair-input-closed-single-forward exact-wide-unicode-nul=true typed-and-caught-errors=true old-aliases-rejected=true native-root-Pending=true checked-Pending-GC=(\d+) checked-return-GC=(\d+) operation-drops=(\d+) queried-drivers=2-if-observed live=0 native-slots<=2',log)
assert len(summaries)==4 and {(a,b) for a,b,*_ in summaries}=={(a,b) for a in ['true','false'] for b in ['true','false']}
assert all(tuple(map(int,row[2:]))==(30,60,30,30,30) for row in summaries)
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==4 and len(p['observer_prefixes'])==2
assert p['compiler_identities']==['2fd805f49c82108f988b3869eeefe207ef393ef3bd2bf5bad746fcb07a4ccd46']
proof=dict(head=r['head'],compiler=p['compiler_identities'][0],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),
 cases=15,export_aliases=2,provider_observer_configurations=4,actual_checked_rows=len(rows),physical_backings=240,
 pending_GC=120,return_GC=120,native_operations=120,actual_artifacts=4,exact_observer_prefixes=2,
 printed_alias_mismatches=mismatches,source_selection_proof_sha256=hashlib.sha256(source.encode()).hexdigest(),
 qualification='One focused Rust test,26other tests filtered. Twelve stdout export-index labels are wrong because the printer divides by14 while actual routing divides by15; actual routes are derived from the unchanged executed controller source and checked scope/case order. Raw logs remain unchanged. Every rejected Source argument call is followed by genuine Pending valid handoff proving earlier owner survival. Closed-second-owner row forwards the first owner; pair inputs, no None/empty input claim. This does not measure allocator attempts, wrong nominal provider types, Pending siblings, cancellation/fault cleanup, generated Rust, default stress or complete workspace.')
(out/'argument-matrix-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
