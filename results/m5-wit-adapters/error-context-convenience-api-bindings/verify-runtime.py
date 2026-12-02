from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert len(a['artifacts'])==1 and len(a['public_aot_input_files'])==2
source=(p/'executed-source/crates/suss-compile/tests/toolchain_profile.rs').read_text()
for name,value in [('sus',re.search(r'let source = "(.*?)";',source).group(1)),('wit',re.search(r'let wit = "(.*?)";',source).group(1))]:
 assert (p/'public-aot-inputs'/f'error-context-convenience.{name}').read_text()==value
assert 'error-context-convenience actual-runtime-messages=2 Unicode-NUL-empty=true unused-selected-alias-enables-API=true' in log
row=a['artifacts'][0];assert f"bytes={row['bytes']} sha256={row['sha256']}" in log
print(json.dumps(dict(passed=10,failed=0,filtered=0,artifacts=1,actual_convenience_runtime_messages=2,compiler='a6a0d34d255b40edfbb03ced6610c5c2a48d6d03663e72afdfcbe7246ecac3ca',qualification='Complete toolchain target plus the actual convenience-entry Source context operations, not full workspace/issue acceptance.')))
