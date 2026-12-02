#!/usr/bin/env python3
from pathlib import Path
import gzip,json,hashlib,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 59 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(a['artifacts'])==6 and len(a['observer_prefixes'])==1
blobs={v['name']:gzip.decompress((p/(v['name']+'.wasm.gz')).read_bytes())for v in a['artifacts']}
assert 'incoming-zero-Rust async-imports=0 complete-imports=' in log
rows=re.findall(r'incoming-zero-rust observed=(false|true) mode=(0|1) scopes=(\d+) scope-pairs=(\d+) recursive-shapes=4 inner-shapes=4 async-imports=0 same-and-distinct=true physical-backing-drops=(\d+) source-completions=(\d+) native-io=0 callback-entry-GC=0 checked-post-Pending-gate-GC=(\d+) checked-return-GC=(\d+) both-generated-Rust-components=true owner-only-waiter-API-rejected=true both-directions=true healthy-roots-empty=true drivers=(\d+) live=0',log)
assert len(rows)==4 and {v[:2]for v in rows}=={(o,m)for o in ['false','true']for m in ['0','1']}
overrides=[v for v in r['command']if v.startswith('SUSS_ASYNC_BORROWED_EXPORT_ZERO_RUST_SCOPES=')];assert len(overrides)<=1
n=int(overrides[0].split('=',1)[1])if overrides else 10000
for o,m,*values in rows:
 assert list(map(int,values))==[n,n,2*n,2*n,2*n,n,2 if o=='true'else 0]
fixture=p/'executed-source/tests/fixtures/wit-incoming-borrow-zero-rust';manifest=json.loads((fixture/'manifest.json').read_text());assert len(manifest['source_hashes'])==9
for name,digest in manifest['source_hashes'].items():assert hashlib.sha256((fixture/name).read_bytes()).hexdigest()==digest
for name in ['provider','consumer']:
 b=blobs['incoming-zero-rust-'+name];assert len(b)==manifest[name]['component_bytes']and hashlib.sha256(b).hexdigest()==manifest[name]['component_sha256']
consumer=(fixture/'consumer/src/lib.rs').read_text();compact=lambda v:re.sub(r'\s+','',v)
for fragment in ['use test::incoming_borrow_nested_rust::storage::{View,statistics}','retained(ticket,leaf),Ok(value)','mode==1&&ticket==20','caller_a.address()','drop(caller_a)','retained(10,i),Err("expired".into())']:
 assert compact(fragment)in compact(consumer),fragment
provider=(fixture/'provider/src/lib.rs').read_text();assert 'counter.get::<CounterState>()'in provider and 'assert_eq!(leaves(&packet), before)'in provider
def u32(b,at):
 value=0;shift=0
 while True:
  byte=b[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35

def leb(value):
 out=bytearray()
 while True:
  byte=value&127;value>>=7;out.append(byte|(128 if value else 0))
  if not value:return bytes(out)

def sections(b):
 assert b[:4]==b'\0asm';at=8;parts=[]
 while at<len(b):
  key=b[at];size,at=u32(b,at+1);parts.append((key,b[at:at+size]));at+=size
 assert at==len(b);return parts

def bodies(code):
 count,at=u32(code,0);result=[]
 for _ in range(count):
  size,at=u32(code,at);result.append(code[at:at+size]);at+=size
 assert at==len(code);return result


compositions=[]
for o in ['false','true']:
 source=blobs['incoming-zero-rust-source-observed-'+o];composed=blobs['incoming-zero-rust-composed-observed-'+o];parts=[v for k,v in sections(composed)if k==4]
 assert parts==[blobs['incoming-zero-rust-provider'],source,blobs['incoming-zero-rust-consumer']]
 compositions.append(dict(observed=o,exact_provider_source_consumer_nested_once_in_order=True,source_sha256=hashlib.sha256(source).hexdigest(),composed_sha256=hashlib.sha256(composed).hexdigest()))
view=lambda v:2+v+int(v!=0)+int(v!=1)
def leaves(i):
 shape=i%4;v=(i//4)%4
 return 1 if shape<2 else 1+view(v)if shape==2 else 1+view(v)+view((v+1)%4)
packet_leaves=2*sum(leaves(i)for i in range(n));all_leaves=4*packet_leaves
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='override'if overrides else'default',scopes_per_same_distinct_variant=n,variants=4,pairs=4*n,caller_physical_disposals=8*n,native_IO=0,Source_completions=8*n,borrowed_leaves_active_and_expired_at_least=all_leaves,callback_entry_GC=0,post_Pending_gate_GC=8*n,return_GC=4*n,artifacts=6,Source_prefixes=1,SDK_source_hashes=9,exact_compositions=compositions,qualification='Actual independent pinned Rust provider/consumer pass recursive incoming borrowed packets into Source with zero selected async imports and real Source completions; native async wait is forbidden. All saved leaves are checked active before release and expired after return; caller disposal preserves Pending sibling. Typed/caught Source errors, independent physical addresses/u64/Unicode/NUL, projected assoc/conj reports and bounded every-driver state execute. Focused scopes do not establish genuine defaults, broader profiles or full workspace/issue/review acceptance.')
(p/'rust-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='exact_compositions'}))
