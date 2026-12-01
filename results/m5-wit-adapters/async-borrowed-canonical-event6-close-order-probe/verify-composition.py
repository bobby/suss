from pathlib import Path
import json,gzip,hashlib
p=Path(__file__).resolve().parent;a=json.loads((p/'artifact-identities.json').read_text())
def blob(name):return gzip.decompress((p/(name+'.wasm.gz')).read_bytes())
def modules(data):
 pos=8;out=[]
 def size(at):
  n=shift=0
  while True:
   b=data[at];at+=1;n|=(b&127)<<shift
   if b<128:return n,at
   shift+=7
 while pos<len(data):
  kind=data[pos];n,start=size(pos+1);end=start+n;assert end<=len(data)
  if kind==1:out.append(data[start:end])
  pos=end
 return out
base=blob('async-borrowed-event6-template-baseline');template=blob('async-borrowed-event6-template');assert len(modules(base))==2 and modules(template)==modules(base)
proof=[]
for observed in ['false','true']:
 names={row['name']for row in a['artifacts']};name=f'async-borrowed-event6-source-observed-{observed}'
 if name not in names:continue
 source=blob(name);caller=blob(f'async-borrowed-event6-caller-observed-{observed}');assert caller.count(source)==1 and modules(caller)==modules(template)
 proof.append(dict(observed=observed,exact_source_embedded_once=True,exact_original_caller_cores=2,source_sha256=hashlib.sha256(source).hexdigest(),caller_sha256=hashlib.sha256(caller).hexdigest()))
(p/'caller-source-core-proof.json').write_text(json.dumps(dict(template_original_cores_unchanged=True,executing_compositions=proof,qualification='Both templates are encoding-only scaffolds. Each retained caller uses the exact Source and original two core modules; raw command outcome governs runtime acceptance. Compositions are not original-component prefixes.'),indent=2)+'\n');print(json.dumps(dict(compositions=len(proof),original_caller_core_modules=2)))
