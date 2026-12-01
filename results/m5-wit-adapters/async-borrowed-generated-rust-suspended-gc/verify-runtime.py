#!/usr/bin/env python3
from pathlib import Path
import gzip,hashlib,json,re
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert re.search(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; 46 filtered',log)
b={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']};assert len(b)==6
m=json.loads((p/'executed-source/tests/fixtures/wit-async-borrowed-rust/manifest.json').read_text());assert len(m['source_hashes'])==9
for name,sha in m['source_hashes'].items():
 rel='tests/fixtures/wit-async-borrowed-rust/'+name
 assert r['inputs'][rel]==sha and hashlib.sha256((p/'executed-source'/rel).read_bytes()).hexdigest()==sha
for name in ['provider','consumer']:
 data=b['borrowed-generated-'+name];assert len(data)==m[name]['component_bytes'] and hashlib.sha256(data).hexdigest()==m[name]['component_sha256']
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
 source=b[f'borrowed-generated-source-observed-{observe}'];composed=b[f'borrowed-generated-composed-observed-{observe}']
 nested=[raw for kind,raw in sections(composed) if kind==4];expected=[b['borrowed-generated-provider'],source,b['borrowed-generated-consumer']];assert nested==expected
 proofs.append(dict(observed=observe,exact_nested_components=[dict(bytes=len(raw),sha256=hashlib.sha256(raw).hexdigest()) for raw in nested]))
assert b['borrowed-generated-source-observed-true'].startswith(b['borrowed-generated-source-observed-false'])
rows=re.findall(r'borrowed-generated observed=(false|true) scopes=(\d+) scope-pairs=(\d+) physical-backing-drops=(\d+) native-io=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) both-generated-Rust-components=true both-directions=true healthy-roots-empty=true drivers=(\d+) live=0',log)
assert len(rows)==2 and {row[0] for row in rows}=={'false','true'}
overrides=[v for v in r['command'] if v.startswith('SUSS_ASYNC_BORROWED_RUST_SCOPES=')]
assert len(overrides)<=1
expected_scopes=int(overrides[0].split('=',1)[1]) if overrides else 10000
assert all(int(row[1])==expected_scopes for row in rows)
for observe,*values in rows:
 n,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert n>=16 and pairs==n and drops==4*n and io==pgc==2*n and rgc==n
 assert drivers== (1 if observe=='true' else 0)
summary=dict(scope_mode='explicit override' if overrides else 'default',scopes_per_variant=expected_scopes,head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_pairs=sum(int(row[1]) for row in rows),physical_rust_backing_drops=sum(int(row[3]) for row in rows),native_io=sum(int(row[4]) for row in rows),checked_pending_gc=sum(int(row[5]) for row in rows),checked_final_gc=sum(int(row[6]) for row in rows),composition=proofs,qualification='Actual original/observed Rust caller -> exact Suss -> Rust borrowed provider, externally suspended and independently checked. Actual command scope mode and counts verified separately. This is not full workspace/review acceptance. Byte identity alone is not execution.')
(p/'rust-runtime-proof.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps({k:v for k,v in summary.items()if k!='composition'}))
