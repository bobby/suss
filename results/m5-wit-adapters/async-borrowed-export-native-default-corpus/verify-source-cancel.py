#!/usr/bin/env python3
from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()

def selected(name):return name.startswith('incoming-borrow-source-cancel-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1

assert r['exit_code']==0 and 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497'] and len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
assert 'borrowed-async=2 upstream-kind=true' in log
rows=re.findall(r'incoming-source-cancel observed=(false|true) scopes=(\d+) caller-disposals=(\d+) native-IO=(\d+) awaited-cleanup=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) body-never-released=true target-expired-before-native=true sibling-Pending-after-target-disposal=true cancel-not-inline=true duplicate-false=true canonical-owner-destructors=0 shapes=(\[[^\n]+?\]) live=0',log)
assert len(rows)==2 and {v[0]for v in rows}=={'false','true'}
overrides=[v for v in r['command']if v.startswith('SUSS_ASYNC_BORROWED_EXPORT_CANCEL_SCOPES=')];assert len(overrides)<=1
n=int(overrides[0].split('=',1)[1])if overrides else 10000
expected=[0]*8
for i in range(n):expected[int(i%2!=0)+2*int(i%4<2)+4*int(i//4%2!=0)]+=1
cleanup=sum(i%4<2 for i in range(n))
for o,scopes,drops,io,ac,pgc,rgc,shapes in rows:
 assert list(map(int,[scopes,drops,io,ac,pgc,rgc]))==[n,2*n,2*n+cleanup,cleanup,n+cleanup,n] and json.loads(shapes)==expected and min(expected)>=2
s=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_cancel.rs').read_text()
for fragment in ['let distinct = scope / 4 % 2 != 0','(true,0,0)','stage.call_concurrent(accessor,(first,)).await?.0==1','target cancellation expired pending sibling','nested canceled/cleanup loans did not drain before target return','drop(store);','canonical_drops.is_empty()','shapes[index + 2 * usize::from(cleanup) + 4 * usize::from(distinct)] += 1']:
 assert re.sub(r'\s+','',fragment) in re.sub(r'\s+','',s),fragment
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scopes_per_variant=n,scope_mode='override'if overrides else'default',source_shapes_per_variant=expected,caller_disposals=4*n,native_IO=4*n+2*cleanup,awaited_cleanup=2*cleanup,checked_Pending_GC=2*n+2*cleanup,checked_return_GC=2*n,artifacts=2,observer_prefixes=1,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(p/'cancel-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
