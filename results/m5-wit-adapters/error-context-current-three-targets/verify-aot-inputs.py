from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'artifact-identities.json').read_text())
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
assert re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out',log)==[('5','0','0','0'),('10','0','0','0'),('10','0','0','0')]
assert 'public-typed-value profiles=42 validated-artifacts=42 adapter-refusals=0 program-runtime-cases=0' in log
assert len(a['artifacts'])==50 and len(a['public_aot_profiles'])==42 and len(a['public_aot_input_files'])==118
assert len(re.findall(r'^public-typed-value artifact-validated=true runtime-unassessed=true ',log,re.M))==42
assert 'actual-adapter-refusal=' not in log
expected={(context,shape,mode)for context in ['root','named','canonical']for shape in ['direct','alias','record','tuple','list','option','result']for mode in ['false','true']}
actual={(row['context'],row['shape'],row['asynchronous'])for row in a['public_aot_profiles']}
assert expected==actual
compiler='4b4365f364267497b855d3a02822aeb4edd7ba1c7dd40ea6bd4d1694b066a38b'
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
print(json.dumps(dict(profiles=42,Source_WIT_files_reconstructed=84,validated_artifacts=42,program_runtime_cases=0,capture_passed=25,capture_filtered=0,qualification='AOT encoding and validation only; no runtime or issue acceptance.')))
