from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()))
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and '1 passed; 0 failed; 0 ignored;' in log
assert 'type=true stable-across-values=true stable-after-close=true caught-Source-errors=0' in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_type_value.rs').read_text()
source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',helper,re.S)[1]
wit=re.search(r'const WIT: &str = "(.*?)";',helper)[1]
for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
 assert (p/'public-aot-inputs'/('error-context-type-value.'+suffix)).read_bytes()==data
 assert hashlib.sha256(data).hexdigest() in log
proof=json.loads((p/'artifact-identities.json').read_text());assert len(proof['artifacts'])==1
row=proof['artifacts'][0];assert f"artifact bytes={row['bytes']} sha256={row['sha256']}" in log
before=p.parent/'error-context-type-value-supported-operations'
old=gzip.decompress((before/'command.log.gz').read_bytes()).decode()
assert 'left: Err("Error: Invalid nominal operation")' in old and '0 passed; 1 failed;' in old
for name in proof['executed_sources']:
 if name=='crates/suss-compile/src/runtime_abi.rs' or name.startswith('crates/suss-compile/src/runtime_abi/'):
  assert (p/'executed-source'/name).read_bytes()==(before/'executed-source'/name).read_bytes(),name
print(json.dumps(dict(normal_type_identity_regression=True,unchanged_shared_Runtime=True,actual_public_AOT_artifact=True,qualification='One focused normal Source type/identity regression; no Pending, stress, complete baseline or issue acceptance inferred.')))
