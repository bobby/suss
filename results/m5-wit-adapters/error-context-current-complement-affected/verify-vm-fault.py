from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test native_fault::vm_codec_failures_consume_context_store_without_guest_recovery ... ok' in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-vm-')];assert len(rows)==7
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_native_fault.rs').read_text()
source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',helper,re.S)[1];wit=re.search(r'const WIT: &str = "(.*?)";',helper)[1]
for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
 assert (p/'public-aot-inputs'/('error-context-native-fault.'+suffix)).read_bytes()==data
 assert hashlib.sha256(data).hexdigest() in log

def uleb(data,at):
 n=shift=0
 while True:
  b=data[at];at+=1;n|=(b&127)<<shift
  if b<128:return n,at
  shift+=7;assert shift<35

def sections(data):
 at=8;result=[]
 while at<len(data):
  kind=data[at];size,start=uleb(data,at+1);end=start+size;assert end<=len(data);result.append((kind,data[start:end]));at=end
 return result

def bodies(data):
 count,at=uleb(data,0);out=[]
 for _ in range(count):
  size,at=uleb(data,at);out.append(data[at:at+size]);at+=size
 assert at==len(data);return out

def exports(data):
 n,at=uleb(data,0);out={}
 for _ in range(n):
  length,at=uleb(data,at);name=data[at:at+length].decode();at+=length;kind=data[at];index,at=uleb(data,at+1);out[name]=(kind,index)
 assert at==len(data);return out
production=blobs['error-context-vm-production.wasm'];before=sections(production)
for mode,entry,target,cleanups in [('write','return-result',30,1),('read','read-result',26,0),('free','return-result',30,1)]:
 patched=blobs[f'error-context-vm-{mode}-observed-false.wasm'];observed=blobs[f'error-context-vm-{mode}-observed-true.wasm'];assert observed.startswith(patched)
 after=sections(patched);assert [i for i,d in before]==[i for i,d in after]
 changed=[(a,b) for a,b in zip(before,after) if a!=b];assert len(changed)==1 and changed[0][0][0]==1
 oldmodule,newmodule=map(sections,[changed[0][0][1],changed[0][1][1]]);assert [i for i,d in oldmodule]==[i for i,d in newmodule]
 changedcode=[(a,b) for a,b in zip(oldmodule,newmodule) if a!=b];assert len(changedcode)==1 and changedcode[0][0][0]==10
 oldcode,newcode=map(bodies,[changedcode[0][0][1],changedcode[0][1][1]]);assert len(oldcode)==len(newcode)
 changedbody=[(i,a,b) for i,(a,b) in enumerate(zip(oldcode,newcode)) if a!=b];assert len(changedbody)==1
 index,a,b=changedbody[0];assert len(b)==len(a)+1
 at=next(i for i,(x,y) in enumerate(zip(a,b)) if x!=y);assert b[at]==0 and b[:at]+b[at+1:]==a
 e=exports(next(d for i,d in oldmodule if i==7));assert e[entry]==(0,target) and target>=index
 assert f'mode={mode} entry={entry}' in log and f'target-function={target}' in log
 for observe in ['false','true']:
  row=f'error-context-vm-fault mode={mode} observed={observe} whole-Store-consumed-before-Native-only-trace=true actual-first-frame={target} both-IO-Pending=true Source-catch=0 Source-cleanups-before-fault={cleanups} guest-after-failure=0 sibling-never-released=true'
  assert row in log
proof=dict(head=r['head'],seconds=r['seconds'],actual_failed_VM_Stores=6,exact_observer_prefixes=3,one_byte_unreachable_patches=3,all_original_function_bytes_retained=True,other_core_modules_and_sections_identical=True,actual_trap_frames_matched=True,artifacts=7,qualification='Actual WRITE/READ/FREE faults, whole Store consumed before Native-only traces. Healthy Source cleanup precedes WRITE/FREE; no Source cleanup runs after fault. Failed-Store canonical context destruction/global refs are unmeasured. No stress, unclaimed result or full workspace claim.')
(p/'vm-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
