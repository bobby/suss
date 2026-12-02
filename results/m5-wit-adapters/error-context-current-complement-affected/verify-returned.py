from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test returned::returned_contexts_retire_raw_results_cancelled_before_copy ... ok' in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-returned-')];assert len(rows)==9
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_returned.rs').read_text()
wit=re.search(r'const WIT: &str = r#"(.*?)"#;',helper,re.S)[1]
for role,const in [('provider','PROVIDER'),('caller','CALLER')]:
 source=re.search('const '+const+r': &str = r#"(.*?)"#;',helper,re.S)[1]
 for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
  assert (p/'public-aot-inputs'/(f'error-context-returned-{role}.'+suffix)).read_bytes()==data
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
provider=blobs['error-context-returned-provider-production.wasm'];provider_obs=blobs['error-context-returned-provider-observed.wasm'];assert provider_obs.startswith(provider)
caller=blobs['error-context-returned-caller-production.wasm'];normal=blobs['error-context-returned-caller-raced-false-base.wasm'];raced=blobs['error-context-returned-caller-raced-true-base.wasm'];assert normal==caller
old,new=sections(caller),sections(raced)
old_modules=[d for i,d in old if i==1];new_modules=[d for i,d in new if i==1];assert new_modules[:-1]==old_modules and len(new_modules)==len(old_modules)+1
# A new wrapper module/instance/alias precedes the changed final lift. All
# other original outer sections, including original core modules, stay exact.
assert len(new)==len(old)+3
lift=max(i for i,(kind,data) in enumerate(old) if kind==8)
assert [i for i,d in new[lift:lift+3]]==[1,2,6]
assert new[:lift]==old[:lift] and new[lift+4:]==old[lift+1:]
assert new[lift+3][0]==old[lift][0]==8
for raced in ['false','true']:
 base=blobs[f'error-context-returned-caller-raced-{raced}-base.wasm'];observed=blobs[f'error-context-returned-caller-raced-{raced}-observed.wasm'];assert observed.startswith(base)
 composed=blobs[f'error-context-returned-composed-raced-{raced}.wasm'];assert [d for i,d in sections(composed) if i==4]==[provider_obs,observed]
 created=4294967296 if raced=='true' else 8589934592
 assert f'provider-stats=4294967296 provider-drops=1 provider-buffers=0 caller-stats={created} caller-drops=2 caller-buffers=0 entire-healthy-Store-consumed-before-Native-assertions=true' in log
assert 'Source-cancellation-probe=Ok("0")' in log and 'Source-cancellation-probe=Ok("1")' in log
assert 'Native-decoded-outcome=Err("cancelled")' in log
assert helper.index('drop(store);\n        println!') < helper.index('assert_eq!(\n            result,')
proof=dict(head=r['head'],seconds=r['seconds'],artifacts=9,Source_WIT_reconstructed=4,Source_observer_prefixes=3,exact_Source_compositions=2,original_core_modules_unchanged=True,other_outer_sections_unchanged=True,actual_Source_cancel_probe=1,raw_returned_canonical_drop_calls=1,normal_caller_created_references=2,cancelled_caller_created_references=1,canonical_caller_drop_calls_both=2,qualification='Actual externally Pending Source provider and normal/Returned-before-COPY Source cancellation. Local wrapper counts and canonical drop calls only; no global refcount or physical destructor measurement, nested/mixed/Ready multi-await/stress/full-workspace acceptance inferred.')
(p/'returned-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
