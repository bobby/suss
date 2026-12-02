from pathlib import Path
import gzip, hashlib, json, re, subprocess, sys
p = Path(__file__).resolve().parent
subprocess.run([sys.executable, str(p / 'verify.py')], check=True)
r = json.loads(gzip.decompress((p / 'command.json.gz').read_bytes()))
a = json.loads((p / 'artifact-identities.json').read_text())
log = gzip.decompress((p / 'command.log.gz').read_bytes()).decode()
assert r['exit_code'] == 0
assert 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out' in log
assert len(a['artifacts']) == 4 and len(a['public_aot_input_files']) == 2
base = p / 'executed-source/tests/fixtures/wit-error-context-controls'
manifest = json.loads((base / 'manifest.json').read_text())
assert len(manifest['source_hashes']) == 13
for name, digest in manifest['source_hashes'].items():
    assert hashlib.sha256((base / name).read_bytes()).hexdigest() == digest
provider = (base / 'provider.wasm').read_bytes()
assert len(provider) == manifest['artifacts']['provider']['component_bytes']
assert hashlib.sha256(provider).hexdigest() == manifest['artifacts']['provider']['component_sha256']
source = (p / 'executed-source/crates/suss-compile/tests/support/error_context_source_sdk.rs').read_text()
program = re.search(r'const SOURCE: &str = r#"(.*?)"#;', source, re.S).group(1)
schema = (base / 'api.wit').read_text() + '\nworld suss-consumer { import api:contexts; export exercise:async func(scope:u32,mode:u32,left:string,right:string)->tuple<u32,string,string>; }'
for suffix, text in [('sus', program), ('wit', schema)]:
    assert (p / 'public-aot-inputs' / f'error-context-Source-SDK.{suffix}').read_text() == text
assert f'Source-sha256={hashlib.sha256(program.encode()).hexdigest()} WIT-sha256={hashlib.sha256(schema.encode()).hexdigest()}' in log
blobs = {row['name']: gzip.decompress((p / 'artifacts' / (row['name'] + '.gz')).read_bytes()) for row in a['artifacts']}
assert blobs['error-context-Source-SDK-Source-observed-true.wasm'].startswith(blobs['error-context-Source-SDK-Source-observed-false.wasm'])
def leb(data, at):
    value = shift = 0
    while True:
        byte = data[at]; at += 1; value |= (byte & 127) << shift
        if byte < 128: return value, at
        shift += 7; assert shift < 35
for observed in ['false', 'true']:
    blob = blobs[f'error-context-Source-SDK-composed-observed-{observed}.wasm']
    at, nested = 8, []
    while at < len(blob):
        section = blob[at]; size, start = leb(blob, at + 1); end = start + size
        assert end <= len(blob)
        if section == 4: nested.append(blob[start:end])
        at = end
    assert nested == [provider, blobs[f'error-context-Source-SDK-Source-observed-{observed}.wasm']]
    assert f'error-context-Source-SDK observed={observed} scopes-per-mode=16 modes=2 created-local-references=64 Source-close-invocations=96 independent-SDK-copies-survive-Source-close=true provider-retained-end=0 local-live-end=0 temporary-buffers-end=0 SDK-source-hashes=13 unsupported-SDK-routes-executed=0 externally-pending-unassessed=true global-refcounts-unassessed=true' in log
compact = re.sub(r'\s+', '', source)
for check in ['Err(error)=>{drop(store);panic!', 'assert_eq!(result,((scope,left,right),))', 'for scope in 0..16u32', 'for mode in 0..2u32']:
    assert re.sub(r'\s+', '', check) in compact, check
proof = dict(head=r['head'], seconds=r['seconds'], original_observed_variants=2,
             modes=['Source construction', 'incoming pinned SDK async construction'],
             scopes_per_mode_per_variant=16, created_local_references=128, Source_close_invocations=192,
             SDK_source_hashes=13, exact_nested_compositions=2, exact_Source_observer_prefix=True,
             qualification='Actual independent SDK copies survive Source close in both modes, with exact Native-decoded strings and local/provider/buffer bounds. No global refcounts, physical destructors, externally Pending calls, cancellation, varied stress or complete acceptance is inferred.')
(p / 'interop-proof.json').write_text(json.dumps(proof, indent=2) + '\n')
print(json.dumps(proof))
