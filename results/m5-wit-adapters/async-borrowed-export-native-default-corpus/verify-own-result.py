#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()

def selected(name):return name.startswith('incoming-own-result-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1

assert r['exit_code']==0 and 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
assert len(a['artifacts'])==2 and len(a['observer_prefixes'])==1
safe=re.findall(r'^incoming-own-result-safe observed=(false|true) caller-backings=1 new-owner-results=1 caller-disposals=2 callee-canonical-destructors=0$',log,re.M)
assert sorted(safe)==['false','true']
negative=re.findall(r'^incoming-own-result-rejected observed=(false|true) nested=(false|true) sibling-Pending=true no-caller-canonical-destructor=true Store-backings=\[1, 2\] resource-guard-function=(\d+) error=(.*?)(?=^incoming-|^artifact=|^test )',log,re.M|re.S)
assert len(negative)==4 and {v[:2]for v in negative}=={(o,n)for o in ['false','true']for n in ['false','true']}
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


def guard_index(b):
 found=[]
 for key,core in sections(b):
  if key!=1:continue
  for kind,exports in sections(core):
   if kind!=7:continue
   count,at=u32(exports,0)
   for _ in range(count):
    size,at=u32(exports,at);name=exports[at:at+size];at+=size;kind=exports[at];index,at=u32(exports,at+1)
    if name==b'\0suss.resource.adapter.check':
     assert kind==0;found.append(index)
   assert at==len(exports)
 assert len(found)==1
 return found[0]
indices={}
for row in a['artifacts']:
 indices[row['name']]=guard_index(gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()))
for o,n,index,error in negative:
 actual=indices['incoming-own-result-observed-'+o]
 assert int(index)==actual and 'uncaught exception propagated out of component' in error
 first=re.search(r'^    0: .*<wasm function (\d+)>',error,re.M);assert first and int(first[1])==actual
source=(p/'executed-source/crates/suss-compile/tests/support/async_borrowed_export_own_result.rs').read_text()
assert source.index('drop(store);\n            let error = outcome.expect_err')<source.index('let message = format!')
assert 'first.func_index()'in source and 'first\n                    .module()'in source
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),safe_new_owner_controls=2,explicit_caller_disposals=4,illegal_direct_and_nested_results=4,failed_Stores_consumed_before_native_only_trace=4,caller_backings_released_only_by_Store=8,callee_caller_canonical_destructors=0,native_async_IO=0,actual_resource_guard_indices=indices,artifacts=2,exact_prefixes=1,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(p/'own-result-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
