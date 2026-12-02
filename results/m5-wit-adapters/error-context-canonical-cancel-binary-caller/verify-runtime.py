from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert '1 passed; 0 failed; 0 ignored;' in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_canonical_cancel.rs').read_text()
source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',helper,re.S)[1]
wit=re.search(r'const WIT: &str = "(.*?)";',helper)[1]
for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
 assert (p/'public-aot-inputs'/('error-context-canonical-cancel.'+suffix)).read_bytes()==data
 assert hashlib.sha256(data).hexdigest() in log
rows=json.loads((p/'artifact-identities.json').read_text())['artifacts'];assert len(rows)==5
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
name='error-context-canonical-cancel'
a=blobs[name+'-source-observed-false.wasm'];b=blobs[name+'-source-observed-true.wasm'];assert b.startswith(a)
template=blobs[name+'-template.wasm'];assert template==(p/'executed-source/crates/suss-compile/tests/fixtures/canonical_standalone_manual_cancel.wasm').read_bytes()
def sections(data):
 at=8;result=[]
 while at<len(data):
  section=data[at];at+=1;size=shift=0
  while True:
   byte=data[at];at+=1;size|=(byte&127)<<shift
   if byte<128:break
   shift+=7;assert shift<35
  end=at+size;assert end<=len(data);result.append((section,data[at:end]));at=end
 return result
old=sections(template);assert sum(i==4 for i,d in old)==1 and sum(i==1 for i,d in old)==2
for observed in ['false','true']:
 new=sections(blobs[name+f'-composed-observed-{observed}.wasm']);assert len(new)==len(old)
 for (i,olddata),(j,newdata) in zip(old,new):
  assert i==j
  assert newdata==(blobs[name+f'-source-observed-{observed}.wasm'] if i==4 else olddata)
 for distinct in ['false','true']:
  assert f'error-context-canonical-cancel observed={observed} distinct={distinct} overlapping-pairs=16 Source-contexts=32 actual-local-canonical-drop-calls=32 canonical-event6=true awaited-cleanup-before-ACK=true closed-target-alias-before-ACK=true unrelated-Pending-sibling-at-ACK=true' in log
proof=dict(head=r['head'],seconds=r['seconds'],runtime_variants=4,overlapping_pairs=64,Source_contexts=128,successful_GC_callbacks=192,Source_WIT_reconstructed=2,artifacts=5,exact_Source_prefixes=1,exact_nested_Source_compositions=2,unchanged_caller_core_modules_per_composition=2,all_other_template_sections_exact=True,qualification='Focused actual canonical cancellation/ACK and awaited context cleanup; local counters, not global refcounts/physical destruction. No stress or unclaimed-result disposal claim. Existing binary caller was used; WAT was not rebuilt.')
(p/'runtime-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
