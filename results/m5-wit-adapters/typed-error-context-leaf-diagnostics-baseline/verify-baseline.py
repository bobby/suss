from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'artifact-identities.json').read_text())
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==101 and r['head_unchanged'] and not r['changed_inputs']
assert re.findall(r'test result: FAILED\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out',log)==[('0','1','0','0')]
assert 'public-typed-value profiles=42 validated-artifacts=0 adapter-refusals=42 program-runtime-cases=0' in log
assert 'unqualified failure' not in log and 'error[E' not in log
assert not a['artifacts'] and len(a['public_aot_profiles'])==42 and len(a['public_aot_input_files'])==84
refusals=re.findall(r'^public-typed-value actual-adapter-refusal=(.*)$',log,re.M)
assert len(refusals)==42
for text in refusals:
 assert 'Portable AOT error-context boundary adapters remain unimplemented' in text or 'Unsupported WIT value ErrorContext' in text,text
expected={(context,shape,mode)for context in ['root','named','canonical']for shape in ['direct','alias','record','tuple','list','option','result']for mode in ['false','true']}
actual={(row['context'],row['shape'],row['asynchronous'])for row in a['public_aot_profiles']}
assert expected==actual
compiler='a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'
for row in a['public_aot_profiles']:
 context,shape,mode=row['context'],row['shape'],row['asynchronous']
 assert row['kind']=='error-context' and row['compiler']==compiler
 leaf='error-context'
 if shape=='direct':declarations,value='',leaf
 elif shape=='alias':declarations,value=f'type inner = {leaf};type payload = inner;','payload'
 elif shape=='record':declarations,value=f'record payload {{ ticket:u64, value:option<{leaf}>, label:string }}','payload'
 elif shape=='tuple':declarations,value=f'type payload = tuple<u64,{leaf},string>;','payload'
 elif shape=='list':declarations,value='',f'list<option<{leaf}>>'
 elif shape=='option':declarations,value='',f'option<{leaf}>'
 elif shape=='result':declarations,value='',f'result<{leaf},string>'
 else:raise AssertionError(shape)
 callable='async func'if mode=='true'else'func'
 if context=='root':
  schema=f'package test:typed-values@1.0.0;world api {{{declarations}export run:{callable}(value:{value})->{value};}}'
  path='run'
 else:
  export='public:values'if context=='named'else'values'
  schema=f'package test:typed-values@1.0.0;interface values {{{declarations}run:{callable}(value:{value})->{value};}}world api {{export {export};}}'
  path=('public'if context=='named'else'test:typed-values/values@1.0.0')+'#run'
 program='(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future]])) (defn run [value] (future value))'if mode=='true'else'(ns app) (defn run [value] value)'
 assert row['selected_path']==path and hashlib.sha256(schema.encode()).hexdigest()==row['wit_sha256'] and hashlib.sha256(program.encode()).hexdigest()==row['source_sha256']
 name=f'error-context-{context}-{shape}-async-{mode}'
 assert (p/'public-aot-inputs'/f'{name}.wit').read_text()==schema
 assert (p/'public-aot-inputs'/f'{name}.sus').read_text()==program
source=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_error_context.rs').read_text()
compact=lambda s:re.sub(r'\s+','',s)
for guard in ['Type::ErrorContext','TypeDefKind::Record(record)','TypeDefKind::Tuple(tuple)','TypeDefKind::Result(result)','resolve.push_str("api.wit",&schema).unwrap()','resolve.select_world(&[package],Some("api")).unwrap()','wit_parser::WorldItem::Type { .. }','assert_eq!(actual,[path.clone()])','contains(&resolve,function.params[0].ty,kind)','contains(&resolve,function.result.unwrap(),kind)','wit_parser::FunctionKind::AsyncFreestanding','wit_parser::FunctionKind::Freestanding','exports:vec![(path,Symbol::namespaced("app","run"))]']:
 assert compact(guard)in compact(source),guard
proof=dict(head=r['head'],compiler=compiler,seconds=r['seconds'],unchanged_inputs=len(r['inputs']),profiles=42,contexts=3,shapes=7,call_modes=2,actual_adapter_refusals=42,Source_WIT_files_reconstructed=84,validated_artifacts=0,program_runtime_cases=0,passed=0,failed=1,filtered=0,qualification='Actual preimplementation public-file-AOT refusal after upstream type graph/function-kind/path/mapping validation. Every exact Source/WIT input is reconstructed independently. No adapter encoding, runtime semantics, Source construction/debug/disposal API, SDK interop, stress or issue acceptance is inferred. The earlier diagnostic-spelling failure retains its separate one-profile scope.')
(p/'baseline-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
print(json.dumps(proof))
