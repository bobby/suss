#!/usr/bin/env python3
from pathlib import Path
import gzip,json,hashlib,re,subprocess,sys
p=Path(__file__).resolve().parent
for verifier in ['verify.py','verify-nested.py','verify-methods.py','verify-no-imports.py']:
 subprocess.run([sys.executable,str(p/verifier)],check=True,stdout=subprocess.DEVNULL)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 47 filtered out' in log
b={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']}
assert len(b)==30 and len(a['observer_prefixes'])==9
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
overrides=[x for x in r['command'] if x.startswith('SUSS_ASYNC_BORROWED_EXPORT_RUST_SCOPES=')];assert len(overrides)==1
n=int(overrides[0].split('=',1)[1]);assert n==16
for observed,*values in rows:
 scopes,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert scopes==pairs==n and drops==io==pgc==2*n and rgc==n and drivers==(2 if observed=='true' else 0)
probes=re.findall(r'borrowed-export-probe profile=(scalar|nested|method|static) canonical=(false|true) validated=true runtime-cases=0',log)
assert len(probes)==8 and set(probes)=={(profile,c) for profile in ['scalar','nested','method','static'] for c in ['false','true']}
phase=re.findall(r'incoming-borrow-authority profile=(scalar|nested|method|static) canonical=(false|true) positive-Macro-witness=true invalid-cases=5 before-user-effects=true runtime-execution=false',log)
assert len(phase)==8 and set(phase)==set(probes) and 'incoming-borrow-authority positive-witnesses=8 invalid-cases=40' in log
nested=json.loads((p/'nested-proof.json').read_text());methods=json.loads((p/'method-proof.json').read_text());noimports=json.loads((p/'no-imports-proof.json').read_text())
pairs=nested['pairs']+methods['method_scope_pairs']+methods['affected_root_scope_pairs']+noimports['pairs']+2*n
physical=nested['caller_physical_drops']+methods['method_caller_drops']+2*methods['affected_root_scope_pairs']+noimports['caller_physical_drops']+4*n
io=nested['native_IO']+methods['method_native_IO']+2*methods['affected_root_scope_pairs']+4*n
assert (pairs,physical,io,noimports['Source_completions'])==(288,576,512,64)
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),selected_tests_passed=7,other_tests_filtered=47,scope_mode='explicit16override for every selected lifetime profile',total_scope_pairs=pairs,caller_physical_drops=physical,native_IO=io,Source_completions=noimports['Source_completions'],recursive_borrowed_leaves=nested['borrowed_leaves'],actual_components=30,Source_observer_prefixes=9,exact_Rust_compositions=2,validated_AOT_profiles=8,positive_incoming_Macro_witnesses=8,invalid_phase_cases=40,qualification='Actual complete selected seven-test incoming-control command after the mixed-member publication repair. Original/observed/native/Rust/root/method/recursive/static/zero-import profiles retain separate source/GC/error qualifications. This selected16-scope command is not whole workspace, genuine defaults, broad Rust nested/member/static, invalid-input allocation/nominal, cancellation/ACK/fault or issue/review acceptance.')
(p/'seven-controls-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
