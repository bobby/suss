from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 18 filtered out' in log
assert 'error-context-patched-SDK-input-control profiles=14 branches-per-profile=2 actual-Native-entries=28 unsupported-inputs=0 whole-Store-consumed-before-Native-only-traces=true Suss-components=0 interop-success-claims=0' in log
paths=re.findall(r'^error-context-SDK-profile-input path=(\S+) Native-entries=1 controlled-entry-stop=true ',log,re.M)
for shape in ['direct','alias','record','tuple','list','option','result']:
 for suffix in ['', '-async']:assert paths.count('echo-'+shape+suffix)==2
assert len(paths)==28 and 'unknown-handle-before-entry=true' not in log
base=p/'executed-source/tests/fixtures/wit-error-context-retained-inputs';manifest=json.loads((base/'manifest.json').read_text())
for name,digest in manifest['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==digest,name
assert 'development-only argument-retention patch' in manifest['generator']
provenance=json.loads((base/'generator-provenance.json').read_text());assert hashlib.sha256((base/'context-argument-retention.patch').read_bytes()).hexdigest()==provenance['patch_sha256']
modified=[]
for name,digest in provenance['files'].items():
 if name=='.cargo-ok':continue
 if hashlib.sha256((base/'vendor/wit-bindgen-rust'/name).read_bytes()).hexdigest()!=digest:modified.append(name)
assert sorted(modified)==['src/bindgen.rs','src/interface.rs']
for name,digest in provenance['modified_sources'].items():assert hashlib.sha256((base/'vendor/wit-bindgen-rust'/name).read_bytes()).hexdigest()==digest
caller=(base/'caller.wasm').read_bytes();assert hashlib.sha256(caller).hexdigest()==manifest['artifacts']['caller']['component_sha256']
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())for row in a['artifacts']};assert len(blobs)==4
stem='error-context-patched-SDK-composite-';assert blobs[stem+'Source-observed-true.wasm'].startswith(blobs[stem+'Source-observed-false.wasm'])
def leb(data,at):
 value=shift=0
 while True:
  byte=data[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35
def nested(blob):
 at=8;out=[]
 while at<len(blob):
  kind=blob[at];size,start=leb(blob,at+1);end=start+size;assert end<=len(blob)
  if kind==4:out.append(blob[start:end])
  at=end
 return out
scopes=None
for observed in ['false','true']:
 assert nested(blobs[stem+f'composed-observed-{observed}.wasm'])==[blobs[stem+f'Source-observed-{observed}.wasm'],caller]
 match=re.search(rf'error-context-patched-SDK-composite observed={observed} scopes-per-profile=(\d+) shapes=7 modes=2 successful-profiles=14 successful-Source-calls=(\d+) Source-local-references=(\d+) actual-Source-canonical-drop-calls=(\d+) SDK-copies-survive-Source-close=true complete-wide-signed-Unicode-NUL-empty-decode=true local-live-end=0 Source-buffer-end=0 SDK-source-hashes=(\d+) development-patched-generator=true unchanged-stock-fixture=false',log);assert match
 n,calls,refs,drops,sources=map(int,match.groups());assert scopes is None or scopes==n;scopes=n;assert calls==n*14 and refs==drops==n*16+((n+1)//2)*4 and sources==len(manifest['source_hashes'])
assert scopes in [16,10000]
if scopes==16:assert 'SUSS_ERROR_CONTEXT_SCOPES=16' in r['command']
else:
 assert r['command'][:3]==['env','-u','SUSS_ERROR_CONTEXT_SCOPES']
 live=json.loads((p/'live-process.json').read_text());assert live['processes'] and all(row['SUSS_ERROR_CONTEXT_SCOPES_present'] is False for row in live['processes'])
 assert live['processes'][0]['command'][1:] == r['command'][r['command'].index('--exact'):] 
 for observed in ['false','true']:
  for done in range(1000,10000,1000):assert f'observed={observed} completed-scopes={done} expected-scopes=10000' in log
proof=dict(head=r['head'],seconds=r['seconds'],passed=2,filtered=18,scopes_per_profile=scopes,patched_SDK_Native_input_entries=28,shapes=7,modes=2,variants=2,Source_SDK_calls=scopes*28,artifacts=4,exact_Source_prefixes=1,exact_Source_SDK_compositions=2,patched_SDK_source_hashes=len(manifest['source_hashes']),modified_upstream_files=modified,qualification='Development-patched SDK control only, qualified separately from unchanged stock SDK failures. Actual Native entry plus independent Rust decode after Source close. Local Source references/buffers do not measure global refcounts, physical context destruction or whole heaps. Not full workspace or whole issue acceptance.')
(p/'retained-sdk-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
