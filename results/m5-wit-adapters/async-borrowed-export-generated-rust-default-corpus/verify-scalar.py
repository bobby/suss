#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 58 filtered out' in log
b={v['name']:gzip.decompress((p/(v['name']+'.wasm.gz')).read_bytes())for v in a['artifacts']if v['name'].startswith('incoming-borrow-rust-')};assert len(b)==6
manifest=json.loads((p/'executed-source/tests/fixtures/wit-incoming-borrow-rust/manifest.json').read_text());assert len(manifest['source_hashes'])==9
for name,sha in manifest['source_hashes'].items():
 rel='tests/fixtures/wit-incoming-borrow-rust/'+name;assert r['inputs'][rel]==sha and hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==sha
for name in ['provider','consumer']:
 raw=b['incoming-borrow-rust-'+name];assert len(raw)==manifest[name]['component_bytes'] and hashlib.sha256(raw).hexdigest()==manifest[name]['component_sha256']
def sections(data):
 assert data[:8]==b'\x00asm\x0d\x00\x01\x00';at=8
 while at<len(data):
  kind=data[at];at+=1;size=0;shift=0
  while True:
   byte=data[at];at+=1;size|=(byte&127)<<shift;shift+=7
   if not byte&128:break
   assert shift<=35
  end=at+size;assert end<=len(data);yield kind,data[at:end];at=end
 assert at==len(data)
for observed in ['false','true']:
 source=b[f'incoming-borrow-rust-source-observed-{observed}'];composed=b[f'incoming-borrow-rust-composed-observed-{observed}']
 assert [raw for kind,raw in sections(composed) if kind==4]==[b['incoming-borrow-rust-provider'],source,b['incoming-borrow-rust-consumer']]
rows=re.findall(r'incoming-borrow-rust observed=(false|true) scopes=(\d+) scope-pairs=(\d+) physical-backing-drops=(\d+) native-io=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) both-generated-Rust-components=true owner-only-waiter-API-rejected=true both-directions=true healthy-roots-empty=true drivers=(\d+) live=0',log)
assert len(rows)==2 and {x[0] for x in rows}=={'false','true'}
overrides=[x for x in r['command'] if x.startswith('SUSS_ASYNC_BORROWED_EXPORT_RUST_SCOPES=')];assert not overrides
n=10000
for observed,*values in rows:
 scopes,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert scopes==pairs==n and drops==io==pgc==2*n and rgc==n and drivers==(2 if observed=='true' else 0)

source=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_rust.rs').read_text();compact=lambda s:re.sub(r'\s+','',s)
for v in ['assert_eq!(state.pending_gc, 2)','assert_eq!(state.suspended_gc, 2)','assert_eq!(state.acknowledgments, 2)']:
 assert compact(v)in compact(source),v
proof=dict(head=r['head'],compiler=a['compiler'],scopes_per_variant=n,scope_mode='default',variants=2,pairs=2*n,caller_physical_disposals=4*n,native_IO=4*n,callback_entry_GC=4*n,post_Pending_gate_GC=4*n,return_GC=2*n,SDK_source_hashes=9,artifacts=6,exact_compositions=2,qualification='Actual generated Rust scalar caller/provider with borrowed forwarding, caller ownership, both orders, real entry/gate/return GC and independent expiry. Source asserts both entry and suspended collections separately; the historical stdout Pending field does not distinguish them by itself. Native matrices/full workspace/review remain separate.')
(p/'scalar-rust-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
