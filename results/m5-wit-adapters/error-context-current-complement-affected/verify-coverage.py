from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
def read(base):
 r=json.loads(gzip.decompress((base/'command.json.gz').read_bytes()));raw=gzip.decompress((base/'command.log.gz').read_bytes());assert r['exit_code']==0 and r['complete']and r['head_unchanged']and not r['changed_inputs'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];return r,raw.decode()
r,log=read(p);assert 'test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out' in log;assert log.count('test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out')==2
actual={};target=None
for line in log.splitlines():
 if m:=re.search(r'Running tests/(\w+)\.rs',line):target=m[1]
 if m:=re.fullmatch(r'test (\S+) \.\.\. ok',line):
  assert target;pair=(target,m[1]);assert pair not in actual;actual[pair]='current-complement'
assert len(actual)==33
context='portable_aot_wit_error_context';mainpath='crates/suss-compile/tests/'+context+'.rs';main=(p/'executed-source'/mainpath).read_text();expected=set(re.findall(r'#\[test\]\s*fn\s+(\w+)',main))
for file,mod in re.findall(r'#\[path = "([^"]+)"\]\s*mod (\w+);',main):
 source=(p/'executed-source/crates/suss-compile/tests'/file).read_text()
 expected.update(mod+'::'+name for name in re.findall(r'#\[test\]\s*fn\s+(\w+)',source))
assert len(expected)==20
production=[name for name in r['inputs']if name.startswith(('crates/suss-compile/src/','crates/suss-compile-generator/'))or name in ['Cargo.toml','Cargo.lock']];bridges=[]
for sub,count in [('five-defaults',5),('patched-SDK-defaults',2)]:
 base=p/'coverage-reference'/sub;old,text=read(base);assert f'test result: ok. {count} passed; 0 failed; 0 ignored;' in text
 for name in production:assert old['inputs'].get(name)==r['inputs'][name],name
 previous_main=(base/'executed-main.rs').read_text();assert hashlib.sha256(previous_main.encode()).hexdigest()==old['inputs'][mainpath]
 if sub=='five-defaults':
  reduced=main
  for suffix,mod in [('input_controls','retained_input_controls'),('composites','retained_composites')]:
   chunk='\n#[path = "support/error_context_retained_'+suffix+'.rs"]\nmod '+mod+';\n';assert reduced.count(chunk)==1;reduced=reduced.replace(chunk,'',1)
  assert reduced.rstrip()==previous_main.rstrip()
 else:assert main==previous_main
 names=re.findall(r'^test (\S+) \.\.\. ok$',text,re.M);assert len(names)==count
 for name in names:
  pair=(context,name);assert pair not in actual;actual[pair]=sub
 for name,digest in old['inputs'].items():
  if name.startswith(('crates/suss-compile/tests/support/error_context_','tests/fixtures/wit-error-context-'))and name in r['inputs']:assert r['inputs'][name]==digest,name
 assert old['command'][:3]==['env','-u','SUSS_ERROR_CONTEXT_SCOPES']
 bridges.append(dict(reference=sub,executing_head=old['head'],actual_passed=count,identical_production_inputs=len(production),main_registration_only_difference=sub=='five-defaults'))
assert {name for target,name in actual if target==context}==expected
for target in ['portable_aot_wit_interface_imports','toolchain_profile']:assert sum(t==target for t,n in actual)==10
proof=dict(head=r['head'],current_command_passed=33,current_command_filtered=7,reference_actual_default_passes=7,unique_named_tests=40,complete_context_target_names=20,whole_other_targets=2,source_bridges=bridges,qualification='Named affected-test coverage with exact production/helper/SDK source equivalence. Five earlier defaults differ in test-module registrations only; their actual frozen command/head qualifications remain. This is not a single unfiltered command, full workspace verification, final-head CI or independent review.')
(p/'affected-coverage-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
