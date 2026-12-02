#!/usr/bin/env python3
from pathlib import Path
import gzip,hashlib,json,re
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert re.search(r'test result: ok\. 4 passed; 0 failed; 0 ignored; 0 measured; 47 filtered',log)
b={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']};assert len(b)==16
m=json.loads((p/'executed-source/tests/fixtures/wit-incoming-borrow-rust/manifest.json').read_text());assert len(m['source_hashes'])==9
for name,sha in m['source_hashes'].items():
 rel='tests/fixtures/wit-incoming-borrow-rust/'+name
 assert r['inputs'][rel]==sha and hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==sha
for name in ['provider','consumer']:
 data=b['incoming-borrow-rust-'+name];assert len(data)==m[name]['component_bytes'] and hashlib.sha256(data).hexdigest()==m[name]['component_sha256']
def sections(data):
 assert data[:8]==b'\x00asm\x0d\x00\x01\x00';at=8
 while at<len(data):
  kind=data[at];at+=1;length=0;shift=0
  while True:
   byte=data[at];at+=1;length|=(byte&127)<<shift;shift+=7
   if not byte&128:break
   assert shift<=35
  end=at+length;assert end<=len(data);yield kind,data[at:end];at=end
 assert at==len(data)
proofs=[]
for observe in ['false','true']:
 source=b[f'incoming-borrow-rust-source-observed-{observe}'];composed=b[f'incoming-borrow-rust-composed-observed-{observe}']
 nested=[raw for kind,raw in sections(composed) if kind==4];expected=[b['incoming-borrow-rust-provider'],source,b['incoming-borrow-rust-consumer']];assert nested==expected
 proofs.append(dict(observed=observe,exact_nested_components=[dict(bytes=len(raw),sha256=hashlib.sha256(raw).hexdigest()) for raw in nested]))
assert b['incoming-borrow-rust-source-observed-true'].startswith(b['incoming-borrow-rust-source-observed-false'])
rows=re.findall(r'incoming-borrow-rust observed=(false|true) scopes=(\d+) scope-pairs=(\d+) physical-backing-drops=(\d+) native-io=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) both-generated-Rust-components=true owner-only-waiter-API-rejected=true both-directions=true healthy-roots-empty=true drivers=(\d+) live=0',log)
assert len(rows)==2 and {row[0] for row in rows}=={'false','true'}
overrides=[v for v in r['command'] if v.startswith('SUSS_ASYNC_BORROWED_EXPORT_RUST_SCOPES=')]
assert len(overrides)<=1
expected_scopes=int(overrides[0].split('=',1)[1]) if overrides else 10000
assert all(int(row[1])==expected_scopes for row in rows)
for observe,*values in rows:
 n,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert n>=16 and pairs==n and drops==2*n and io==pgc==2*n and rgc==n
 assert drivers== (2 if observe=='true' else 0)
probes=re.findall(r'borrowed-export-probe profile=(scalar|nested|method|static) canonical=(false|true) validated=true runtime-cases=0',log)
assert set(probes)=={(profile,canonical) for profile in ['scalar','nested','method','static'] for canonical in ['false','true']} and len(probes)==8
native=re.findall(r'incoming-borrow-lifetime observed=(false|true) scopes=(\d+) pairs=(\d+) caller-physical-drops=(\d+) native-IO=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) borrowed-forwarding=true owner-only-waiter-API-rejected=true same-and-distinct-export-rows=true caller-ownership-preserved=true target-sibling-scopes-independent=true expired-before-native=true canonical-owner-destructor-calls=0 incoming-driver-queries-per-pair=(\d+) live=0 native-slots<=2',log)
assert len(native)==2 and {row[0] for row in native}=={'false','true'}
ns=[v for v in r['command'] if v.startswith('SUSS_ASYNC_BORROWED_EXPORT_SCOPES=')];assert len(ns)<=1
native_scopes=int(ns[0].split('=',1)[1]) if ns else 10000
for observe,*values in native:
 n,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert n==pairs==native_scopes and n>=16 and drops==io==pgc==2*n and rgc==n
 assert drivers==(2 if observe=='true' else 0)
assert b['incoming-borrow-lifetime-observed-true'].startswith(b['incoming-borrow-lifetime-observed-false'])
summary=dict(public_validated_profiles=len(probes), native_scope_pairs=2*native_scopes, native_caller_physical_drops=4*native_scopes, native_caller_io=4*native_scopes, native_canonical_owner_destructor_calls=0, scope_mode='explicit override' if overrides else 'default',scopes_per_variant=expected_scopes,head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_pairs=sum(int(row[1]) for row in rows),physical_rust_backing_drops=sum(int(row[3]) for row in rows),native_io=sum(int(row[4]) for row in rows),checked_pending_gc=sum(int(row[5]) for row in rows),checked_final_gc=sum(int(row[6]) for row in rows),composition=proofs,qualification='Actual incoming borrowed exports across native and independent Rust callers/providers, externally suspended, independently varied and checked; caller ownership retained and explicitly disposed, expired views reject before native entry, Pending sibling independent. Eight other profiles validate only. Explicit focused counts do not establish defaults, cancellation/ACK, input allocator/fault matrices or workspace/review acceptance. Byte identity alone is not execution.')
(p/'incoming-runtime-proof.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps({k:v for k,v in summary.items()if k!='composition'}))
