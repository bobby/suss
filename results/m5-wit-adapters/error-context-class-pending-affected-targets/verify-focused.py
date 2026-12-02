from pathlib import Path
import gzip, hashlib, json, re, subprocess, sys
p = Path(__file__).resolve().parent
subprocess.run([sys.executable, str(p / 'verify.py')], check=True)
r = json.loads(gzip.decompress((p / 'command.json.gz').read_bytes()))
a = json.loads((p / 'artifact-identities.json').read_text())
log = gzip.decompress((p / 'command.log.gz').read_bytes()).decode()
assert r['exit_code'] == 0
targets = [r['command'][i + 1] for i, word in enumerate(r['command']) if word == '--test']
assert set(targets) == {'portable_aot_wit_error_context', 'toolchain_profile', 'portable_aot_wit_interface_imports'} and len(targets) == 3
assert re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out', log) == [('11','0','0','0'),('10','0','0','0'),('10','0','0','0')]
compiler = '422b747312982d3c772aaf4b6b39ab5ae2f12661e3b2209bc7ba8c352f206bb7'
assert len(a['artifacts']) == 62 and len(a['public_aot_profiles']) == 42 and len(a['public_aot_input_files']) == 128
assert 'public-typed-value profiles=42 validated-artifacts=42 adapter-refusals=0 program-runtime-cases=0' in log
assert all(row['compiler'] == compiler for row in a['public_aot_profiles'])
blobs = {row['name']: gzip.decompress((p / 'artifacts' / (row['name'] + '.gz')).read_bytes()) for row in a['artifacts']}
base = p / 'executed-source/tests/fixtures/wit-error-context-controls'
m = json.loads((base / 'manifest.json').read_text())
assert len(m['source_hashes']) == 13
for name, digest in m['source_hashes'].items():
    assert hashlib.sha256((base / name).read_bytes()).hexdigest() == digest
for role in ['provider', 'consumer']:
    data = (base / (role + '.wasm')).read_bytes()
    assert len(data) == m['artifacts'][role]['component_bytes'] and hashlib.sha256(data).hexdigest() == m['artifacts'][role]['component_sha256']
def leb(data, at):
    value = shift = 0
    while True:
        byte = data[at]; at += 1; value |= (byte & 127) << shift
        if byte < 128: return value, at
        shift += 7; assert shift < 35
def nested(blob):
    at, result = 8, []
    while at < len(blob):
        section = blob[at]; size, start = leb(blob, at + 1); end = start + size
        assert end <= len(blob)
        if section == 4: result.append(blob[start:end])
        at = end
    return result
for observed in ['false', 'true']:
    consumer = blobs[f'error-context-Source-SDK-Source-observed-{observed}.wasm']
    assert nested(blobs[f'error-context-Source-SDK-composed-observed-{observed}.wasm']) == [(base/'provider.wasm').read_bytes(), consumer]
    assert f'error-context-Source-SDK observed={observed} scopes-per-mode=16 modes=2 created-local-references=64 Source-close-invocations=96 independent-SDK-copies-survive-Source-close=true provider-retained-end=0 local-live-end=0 temporary-buffers-end=0 SDK-source-hashes=13 unsupported-SDK-routes-executed=0 externally-pending-unassessed=true global-refcounts-unassessed=true' in log
    assert f'error-context-Source observed={observed} scopes=16 created-local-references=32 actual-canonical-drop-calls=32 invalid-cases=48 incoming-or-debug-buffers-live=0 Native-identity-while-Source-reference-live=true equal-message-distinct-contexts=true forwarding-does-not-move=true duplicate-close-noop=true independent-guest-retention-unassessed=true global-refcounts-unassessed=true' in log
for prefix in ['error-context-Source', 'error-context-Source-SDK-Source']:
    assert blobs[prefix+'-observed-true.wasm'].startswith(blobs[prefix+'-observed-false.wasm'])
assert 'error-context-convenience actual-runtime-messages=2 Unicode-NUL-empty=true unused-selected-alias-enables-API=true' in log
assert re.findall(r'^error-context-SDK-control mode=(\d) scopes=16 ',log,re.M) == ['0','2']
assert re.findall(r'^error-context-SDK-control mode=(\d) scope=0 whole-Store-consumed-before-Native-only-error=true',log,re.M) == ['1','3','4']
assert log.count('unknown handle index 1') == 14
assert 'unsupported-counted-as-interoperability-success=false Suss-runtime-cases=0' in log
assert 'error-context-authority positive-Macro-witnesses=4 invalid-cases=44 complete-selected-callables=2 runtime-execution=false' in log
cases = re.findall(r'^error-context-authority async=(true|false) canonical=(true|false) negative=(.*?) before-Macro=true diagnostic=',log,re.M)
assert len(cases) == len(set(cases)) == 44
for mode in ['false','true']:
    for canonical in ['false','true']:
        assert sum(row[:2] == (mode,canonical) for row in cases) == 11
authority = (p/'executed-source/crates/suss-compile/tests/support/error_context_authority.rs').read_text()
program = json.loads('"'+re.search(r'const SOURCE: &str = "(.*?)";',authority,re.S).group(1)+'"')
schemas = {}
for asynchronous in [False,True]:
    for canonical in [False,True]:
        callable = 'async func' if asynchronous else 'func'
        selection = 'operations' if canonical else 'api:operations'
        schema = f'package test:context-authority@1.0.0; interface operations {{make:{callable}()->error-context;}} world api {{import {selection};export run:{callable}(value:error-context)->error-context;}}'
        for text in [schema,schema.replace('world api {','world api {type unsupported = future<error-context>;')]:
            schemas[hashlib.sha256(text.encode()).hexdigest()] = text
inputs = re.findall(r'^error-context-authority-input Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64}) owned-API-namespace=(true|false) upstream-selected-callables=2$',log,re.M)
assert len(inputs) == 48 and len(schemas) == 8
for source_hash,wit_hash,owned in inputs:
    assert source_hash == hashlib.sha256(program.encode()).hexdigest() and wit_hash in schemas
    name = f'error-context-authority-{wit_hash}-owned-{owned}'
    assert (p/'public-aot-inputs'/(name+'.sus')).read_text() == program
    assert (p/'public-aot-inputs'/(name+'.wit')).read_text() == schemas[wit_hash]
    if owned == 'true':
        assert (p/'public-aot-inputs'/(name+'-owned.sus')).read_text() == '(ns suss.error-context) (def new identity)'

newbase=p/'executed-source/tests/fixtures/wit-error-context-composites'
n=json.loads((newbase/'manifest.json').read_text());assert len(n['source_hashes'])==14
for name,digest in n['source_hashes'].items():assert hashlib.sha256((newbase/name).read_bytes()).hexdigest()==digest
for role in ['caller','probe']:
 data=(newbase/(role+'.wasm')).read_bytes();assert hashlib.sha256(data).hexdigest()==n['artifacts'][role]['component_sha256']
for observed in ['false','true']:
 assert nested(blobs[f'error-context-composite-composed-observed-{observed}.wasm'])==[blobs[f'error-context-composite-Source-observed-{observed}.wasm'],(newbase/'caller.wasm').read_bytes()]
 assert nested(blobs[f'error-context-Source-composite-composed-observed-{observed}.wasm'])==[blobs[f'error-context-Source-composite-provider-observed-{observed}.wasm'],blobs[f'error-context-Source-composite-caller-observed-{observed}.wasm']]
 assert f'error-context-composite observed={observed} scopes-per-supported-profile=16 supported-sync-profiles=5 successful-Source-calls=80' in log
 assert f'error-context-Source-composite observed={observed} scopes-per-mode=16 shapes=7 modes=2 payload-transports=224' in log
 assert f'error-context-pending observed={observed} overlapping-pairs=16 local-context-refs=32 actual-canonical-context-drop-calls=32' in log
for prefix in ['error-context-composite-Source','error-context-Source-composite-provider','error-context-Source-composite-caller','error-context-pending']:
 assert blobs[prefix+'-observed-true.wasm'].startswith(blobs[prefix+'-observed-false.wasm'])
assert 'error-context-type-value type=true stable-across-values=true stable-after-close=true caught-Source-errors=0' in log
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

proof=dict(head=r['head'],compiler=compiler,seconds=r['seconds'],passed=31,failed=0,ignored=0,filtered=0, frozen_sources=len(a['executed_sources']),retained_Source_WASM_artifacts=62,Source_WIT_files=128,public_AOT_profiles=42,exact_Source_observer_prefixes=6,exact_nested_compositions=6,SDK_source_hashes=27,authority_negative_cases=44,authority_positive_Macro_witnesses=4,authority_actual_input_rows=48,qualification='Complete three named targets only; not full workspace or issue acceptance. Forty-two AOT-only cases are not runtime. SDK-only outer compositions used temporary output in this command; their exact SDK fixture bytes and raw identities are retained, but those outer bytes are not claimed retained here. Nine unsupported SDK input routes and five other characterized failures do not count as positive interop. Pending control covers Source cancellation/cleanup, not canonical event6/ACK, unclaimed results or stress. Local counters are not global refcounts or physical destructors.')
(p/'focused-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
