#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());raw=gzip.decompress((p/'command.log.gz').read_bytes());log=raw.decode()

def selected(name):return name.startswith('incoming-nested-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==8 and len(a['observer_prefixes'])==4

assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs'] and hashlib.sha256(raw).hexdigest()==r['log_sha256']
assert 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
blobs={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']};assert len(blobs)==8 and len(a['observer_prefixes'])==4
for row in a['artifacts']:assert len(blobs[row['name']])==row['bytes'] and hashlib.sha256(blobs[row['name']]).hexdigest()==row['sha256']
for row in a['observer_prefixes']:assert blobs[row['observed']].startswith(blobs[row['base']])
profiles=re.findall(r'public-file-aot incoming-nested static=(false|true) canonical=(false|true) complete-imports=4 complete-exports=9 upstream-kind=true',log)
assert len(profiles)==4 and set(profiles)=={(s,c) for s in ['false','true'] for c in ['false','true']}
rows=re.findall(r'incoming-nested static=(false|true) canonical=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) borrowed-leaves=(\d+) caller-disposals=(\d+) native-IO=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) shapes=4 inner-shapes=4 normal-typed-Source-errors=true source-assoc-conj=true all-leaves-expire-before-native=true canonical-owner-destructor-calls=0 driver-queries-per-pair=(\d+) live=0 native-slots<=2',log)
assert len(rows)==8 and {row[:3] for row in rows}=={(s,c,o) for s in ['false','true'] for c in ['false','true'] for o in ['false','true']}
overrides=[x for x in r['command'] if x.startswith('SUSS_ASYNC_BORROWED_EXPORT_NESTED_SCOPES=')];assert len(overrides)<=1
n=int(overrides[0].split('=',1)[1]) if overrides else 10000
view=lambda v:2+v+int(v!=0)+int(v!=1)
def leaves(i):
 shape=i%4;v=(i//4)%4
 return 1 if shape<2 else 1+view(v) if shape==2 else 1+view(v)+view((v+1)%4)
expected_leaves=2*sum(leaves(i) for i in range(n))
for static,canonical,observed,*values in rows:
 scopes,pairs,leaf_count,drops,io,pgc,rgc,drivers=map(int,values)
 assert scopes==pairs==n and n>=16 and leaf_count==expected_leaves and drops==io==pgc==2*n and rgc==n
 assert drivers==(2 if observed=='true' else 0)
source=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_nested.rs').read_text()
assert 'for leaf in 0..leaves[index]' in source and 'for leaf in 0..leaves[sibling]' in source and 'n & 0xffff_ffff' in source
code=(p/'executed-source/crates/suss-compile/src/portable/aot/async_world.rs').read_text()
for name in ['Constructor','Method','Static','AsyncStatic','AsyncMethod']:assert f'FunctionKind::{name}(_)' in code
assert 'super::interface_exports::resolved_component(' in code
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='explicit override' if overrides else 'default',scopes_per_variant=n,configurations=8,pairs=8*n,borrowed_leaves=8*expected_leaves,caller_physical_drops=16*n,native_IO=16*n,checked_Pending_GC=16*n,checked_return_GC=8*n,artifacts=8,observer_prefixes=4,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(p/'nested-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
