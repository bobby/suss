from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
base=p/'executed-source/tests/fixtures/wit-future-reader-rust';manifest=json.loads((base/'manifest.json').read_text());assert manifest['generator']=='unmodified wit-bindgen=0.61.1; locked standard wit-component'
for name,digest in manifest['source_hashes'].items():assert hashlib.sha256((base/name).read_bytes()).hexdigest()==digest,name
sdk=(base/'caller.wasm').read_bytes();assert hashlib.sha256(sdk).hexdigest()==manifest['artifacts']['caller']['component_sha256']
for saved,original in [('typed-future-reader.sus','source.sus'),('typed-future-reader.wit','api.wit')]:assert (p/'public-aot-inputs'/saved).read_bytes()==(base/original).read_bytes()
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes())for row in a['artifacts']};assert len(blobs)==4
for row in a['artifacts']:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
prefix='typed-future-reader-';assert blobs[prefix+'Source-observed-true.wasm'].startswith(blobs[prefix+'Source-observed-false.wasm'])
def leb(data,at):
 value=shift=0
 while True:
  byte=data[at];at+=1;value|=(byte&127)<<shift
  if byte<128:return value,at
  shift+=7;assert shift<35
def nested(data):
 at=8;out=[]
 while at<len(data):
  kind=data[at];size,start=leb(data,at+1);end=start+size;assert end<=len(data)
  if kind==4:out.append(data[start:end])
  at=end
 return out
counts=[]
for observed in ['false','true']:
 assert nested(blobs[prefix+f'composed-observed-{observed}.wasm'])==[blobs[prefix+f'Source-observed-{observed}.wasm'],sdk]
 m=re.search(rf'typed-future-reader observed={observed} scopes-per-mode=(\d+) actual-Source-calls=(\d+) forwarded-readers=(\d+) explicitly-closed-readers=(\d+) stale-moved-or-closed-rejections=(\d+) independent-wide-decode=true original-writer-pair-preserved=true actual-SDK-Pending-before-read=true SDK-fallback-invocations=0 canonical-buffers-end=0 global-endpoint-counts-unassessed=true',log);assert m
 scopes,calls,forwarded,closed,stale=map(int,m.groups());assert calls==scopes*11 and forwarded==closed==scopes and stale==scopes*4;counts.append(scopes)
assert counts[0]==counts[1]and counts[0]in[16,10000];scopes=counts[0]
if scopes==16:assert 'SUSS_TYPED_FUTURE_SCOPES=16' in r['command']
else:
 assert r['command'][:3]==['env','-u','SUSS_TYPED_FUTURE_SCOPES'];live=json.loads((p/'live-process.json').read_text());assert live['scope_override_absent']
 for observed in ['false','true']:
  for done in range(1000,10000,1000):assert f'typed-future-reader-stress observed={observed} completed-scopes={done} expected-scopes=10000' in log
source=(base/'source.sus').read_text();assert '(suss.resource/close! reader)' in source and '(reset! saved reader) reader' in source
caller=(base/'caller/src/lib.rs').read_text();assert 'writer.write(value)' in caller and 'api::echo(reader)' in caller and 'pending >= 1' in caller and 'FALLBACKS.load' in caller
harness=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_future_readers.rs').read_text();assert 'u64::MAX - u64::from(scope)' in harness and 'drop(store)' in harness
proof=dict(head=r['head'],seconds=r['seconds'],passed=1,scopes_per_mode_per_variant=scopes,actual_reader_transports=scopes*4,forwarded_readers=scopes*2,explicitly_closed_readers=scopes*2,stale_moved_or_closed_rejections=scopes*8,Source_calls_derived_from_frozen_SDK_branches=scopes*22,SDK_source_hashes=len(manifest['source_hashes']),artifacts=4,exact_Source_prefixes=1,exact_Source_SDK_compositions=2,qualification='Actual sync-only zero-host-import Source reader forwarding across equivalent schema declarations, original-writer channel identity, explicit readable closure and stale aliases. Independent Rust wide-value decode and SDK Pending observations, zero observed Source transfer buffers. Generic opaque ownership carrier/journal, distinct canonical future drop callback. Not Source read/write/new APIs, Source Pending IO/cancellation, global endpoint counts/physical destruction, complete workspace or issue acceptance.')
(p/'reader-runtime-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
