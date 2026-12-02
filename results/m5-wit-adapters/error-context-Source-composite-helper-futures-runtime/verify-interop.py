from pathlib import Path
import gzip, hashlib, json, re, subprocess, sys
p = Path(__file__).resolve().parent
subprocess.run([sys.executable, str(p/'verify.py')], check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'artifact-identities.json').read_text())
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out' in log
assert len(a['artifacts'])==6 and len(a['public_aot_input_files'])==4
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in a['artifacts']}
def leb(data,at):
    value=shift=0
    while True:
        byte=data[at];at+=1;value|=(byte&127)<<shift
        if byte<128:return value,at
        shift+=7;assert shift<35
for observed in ['false','true']:
    blob=blobs[f'error-context-Source-composite-composed-observed-{observed}.wasm']
    at=8;nested=[]
    while at<len(blob):
        section=blob[at];size,start=leb(blob,at+1);end=start+size;assert end<=len(blob)
        if section==4:nested.append(blob[start:end])
        at=end
    assert nested==[blobs[f'error-context-Source-composite-provider-observed-{observed}.wasm'],blobs[f'error-context-Source-composite-caller-observed-{observed}.wasm']]
    assert f'error-context-Source-composite observed={observed} scopes-per-mode=16 shapes=7 modes=2 payload-transports=224 provider-local-refs=288 caller-local-refs=576 actual-canonical-drop-calls=864 both-local-live-end=0 both-buffer-end=0 independent-returned-copies-survive-all-other-closes=true wide-signed-Unicode-NUL-empty-Native-decode=true externally-pending-unassessed=true global-refcounts-unassessed=true' in log
for role in ['provider','caller']:
    assert blobs[f'error-context-Source-composite-{role}-observed-true.wasm'].startswith(blobs[f'error-context-Source-composite-{role}-observed-false.wasm'])
    program=(p/'public-aot-inputs'/f'error-context-Source-composite-{role}.sus').read_bytes()
    schema=(p/'public-aot-inputs'/f'error-context-Source-composite-{role}.wit').read_bytes()
    assert f'role={role} compiler-source-sha256=4b4365f364267497b855d3a02822aeb4edd7ba1c7dd40ea6bd4d1694b066a38b Source-sha256={hashlib.sha256(program).hexdigest()} WIT-sha256={hashlib.sha256(schema).hexdigest()}' in log
caller=(p/'executed-source/crates/suss-compile/tests/support/error_context_source_composites.rs').read_text()
program=re.search(r'fn client_source\(\) -> String \{\s*r#"(.*?)"#',caller,re.S).group(1)
assert (p/'public-aot-inputs/error-context-Source-composite-caller.sus').read_text()==program
provider=(p/'executed-source/crates/suss-compile/tests/support/error_context_composites.rs').read_text()
program=re.search(r'fn source\(\) -> String \{\s*let mut program = r#"(.*?)"#',provider,re.S).group(1)
leaves=[('direct','[value]'),('alias','[value]'),('record','[(:context value) (if (= :some (first (:repeated value))) (second (:repeated value)) nil)]'),('tuple','[(get value 1) (if (= :some (first (get value 3))) (second (get value 3)) nil)]'),('list','(reduce (fn [acc leaf] (if (= :some (first leaf)) (conj acc (second leaf)) acc)) [] value)'),('option','(if (= :some (first value)) [(second value)] [])'),('result','(if (= :ok (first value)) [(second value)] [])')]
for shape,values in leaves:
    for asynchronous in [False,True]:
        suffix='-async' if asynchronous else ''
        body=f'(do (save ticket {values}) {{:scope ticket :payload value}})'
        if asynchronous:body=f'(future {body})'
        program+=f'(defn echo-{shape}{suffix} [ticket value] {body})\n'
assert (p/'public-aot-inputs/error-context-Source-composite-provider.sus').read_text()==program
schema=(p/'executed-source/tests/fixtures/wit-error-context-composites/api.wit').read_text()
assert (p/'public-aot-inputs/error-context-Source-composite-provider.wit').read_text()==schema
assert (p/'public-aot-inputs/error-context-Source-composite-caller.wit').read_text()==schema+'\nworld source-client {import api:contexts;export exercise:async func(scope:u32,asynchronous:bool,wide:u64,signed:s64,label:string)->tuple<u32,u64,i64,string>;}'.replace('i64','s64')
compact=re.sub(r'\s+','',caller)
for check in ['Err(error)=>{drop(store);panic!', 'for scope in 0..16u32', 'for asynchronous in [false,true]', 'let wide=u64::MAX-u64::from(scope)*19', 'let signed=i64::MIN+i64::from(scope)*37', 'created*multiplier,0', 'healthy!(store.gc(None))']:
    assert re.sub(r'\s+','',check) in compact,check
proof=dict(head=r['head'],seconds=r['seconds'],Source_components_per_composition=2,variants=2,scopes_per_mode=16,shapes=7,modes=2,payload_transports=448,observed_provider_local_refs_and_drop_calls=288,observed_caller_local_refs_and_drop_calls=576,artifacts=6,exact_Source_observer_prefixes=2,exact_nested_Source_compositions=2,Source_WIT_inputs_reconstructed=4,qualification='Actual normal Source/Source interop only. Raw inherited composition label incorrectly says SDK/Suss1; exact bytes prove two Source components. No SDK coverage, global refcount/physical destruction, externally Pending/cancellation, varied stress or full workspace/issue acceptance is inferred.')
(p/'source-composite-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
print(json.dumps(proof))
