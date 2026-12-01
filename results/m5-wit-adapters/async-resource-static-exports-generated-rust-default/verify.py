from pathlib import Path
import gzip,json,re,hashlib,sys
out=Path(__file__).resolve().parent;scopes=10000
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode();assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 33 filtered' in log
rows=re.findall(r'^static-export-rust canonical=(false|true) observed=(false|true) scopes=(\d+) backing-drops=(\d+) operation-drops=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) exact-wide-native-Rust=true exact-physical-id-address=true two-selected-static-aliases=true native-consume-and-Rust-drop=true queried-drivers=6-if-observed live=0 native-slots<=1',log,re.M)
operations=3*scopes-(scopes+2)//3;assert len(rows)==4 and {(a,b) for a,b,*_ in rows}=={(a,b) for a in ['false','true'] for b in ['false','true']};assert all(tuple(map(int,row[2:]))==(scopes,scopes,operations,operations,scopes) for row in rows)
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==9 and len(p['observer_prefixes'])==2;blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
fixture=out/'executed-source/tests/fixtures/wit-static-export-rust';manifest=json.loads((fixture/'manifest.json').read_text());assert manifest['wit_bindgen']=='0.61.1'
for name,sha in manifest['sources'].items():assert hashlib.sha256((fixture/name).read_bytes()).hexdigest()==sha
consumer=blobs['static-export-rust-consumer'];assert (fixture/'consumer.wasm').read_bytes()==consumer;assert len(consumer)==manifest['component']['bytes'] and hashlib.sha256(consumer).hexdigest()==manifest['component']['sha256']
core=(fixture/'consumer.core.wasm').read_bytes();assert len(core)==manifest['core']['bytes'] and hashlib.sha256(core).hexdigest()==manifest['core']['sha256']
def u32(b,at):
 value=0;shift=0
 while True:
  byte=b[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35

def sections(b):
 assert b[:4]==b'\0asm';at=8;parts=[]
 while at<len(b):
  key=b[at];size,at=u32(b,at+1);parts.append((key,b[at:at+size]));at+=size
 assert at==len(b);return parts
proofs=[]
for canonical in ['false','true']:
 template=sections((fixture/('compose-canonical-'+canonical+'.wasm')).read_bytes());assert sum(key==4 for key,data in template)==2
 for observe in ['false','true']:
  suffix='-canonical-'+canonical+'-observed-'+observe;source=blobs['static-export-rust-source'+suffix];composed=blobs['static-export-rust-composed'+suffix];after=sections(composed)
  assert len(after)==len(template) and [key for key,data in after]==[key for key,data in template];assert [data for key,data in after if key==4]==[source,consumer];assert all(a==b for a,b in zip(template,after) if a[0]!=4)
  assert composed.count(source)==composed.count(consumer)==1
  proofs.append(dict(canonical_provider=canonical,observed=observe,exact_source_embedding=1,exact_generated_rust_embedding=1,all_other_template_sections_unchanged=True))
 stem='static-export-rust-source-canonical-'+canonical+'-observed-';assert blobs[stem+'true'].startswith(blobs[stem+'false'])
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scopes_each=scopes,configurations=4,rust_calls=4*scopes,physical_backing_drops=4*scopes,native_operation_drops=4*operations,checked_pending_gc=4*operations,checked_return_gc=4*scopes,actual_artifacts=9,exact_source_observer_prefixes=2,composition_proofs=proofs,pinned_wit_bindgen='0.61.1',fixture_source_hashes=len(manifest['sources']),qualification='Independent generated Rust resource static make/relay/consume and Rust destructor, both selected Source aliases, original/observed × named/canonical native providers. Independently decoded exact wide values and native physical type/id/address, externally released true Pending I/O, healthy Source boundary/driver/lease/native-slot retirement. SDK build/componentization has its own receipt. Template encoding alone is not execution. Source observers do not bound the entire generated Rust guest heap or process RSS; complete workspace/final-head CI/independent review remain separate.')
(out/'generated-rust-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items() if k!='composition_proofs'}|dict(composition_proofs=len(proofs))))
