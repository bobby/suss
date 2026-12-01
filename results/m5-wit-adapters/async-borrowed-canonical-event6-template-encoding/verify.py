"""Check retained encoding bytes; execute no parser, guest or build."""
from pathlib import Path
import gzip,hashlib,json
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
a=json.loads((p/'encoding-proof.json').read_text())
sha=lambda b:hashlib.sha256(b).hexdigest()
assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged']
assert sha(gzip.decompress((p/'command.log.gz').read_bytes()))==r['log_sha256']
assert r['head']==a['head'] and len(r['inputs'])==a['unchanged_inputs']
assert sha((p/'input.wat').read_bytes())==a['input_wat_sha256']==r['inputs']['crates/suss-compile/tests/fixtures/canonical_borrowed_event6_export_pair.wat']
assert sha((p/'encoder.rs').read_bytes())==a['wrapper_source_sha256']
raw=gzip.decompress((p/'template.wasm.gz').read_bytes())
assert len(raw)==a['output_wasm_bytes'] and sha(raw)==a['output_wasm_sha256']
assert a['tool_and_library_unchanged']
print(json.dumps(dict(exit_code=0,encoded_bytes=len(raw),qualification='Retained encoding-only bytes/receipt verified. Tool/library hashes are retained observations; binaries are not embedded or rerun here. No component validation, application Store or runtime acceptance.')))
