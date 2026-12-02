from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 13 filtered out' in log
m=re.search(r'error-context-Source observed=false scopes=(\d+) ',log);assert m;scopes=int(m[1]);assert scopes in [16,10000]
helper=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_error_context.rs').read_text();assert '.map_or(10_000,' in helper and 'SUSS_ERROR_CONTEXT_SCOPES' in helper
assert ('SUSS_ERROR_CONTEXT_SCOPES=16' in r['command']) if scopes==16 else (r['command'][:3]==['env','-u','SUSS_ERROR_CONTEXT_SCOPES'])
assert len(a['artifacts'])==18
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in a['artifacts']}
for row in a['artifacts']:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
sdk={}
for name,count in [('wit-error-context-controls',13),('wit-error-context-composites',14)]:
 base=p/'executed-source/tests/fixtures'/name;manifest=json.loads((base/'manifest.json').read_text());assert len(manifest['source_hashes'])==count
 for path,digest in manifest['source_hashes'].items():assert hashlib.sha256((base/path).read_bytes()).hexdigest()==digest
 sdk[name]={}
 for role,row in manifest['artifacts'].items():
  data=(base/(role+'.wasm')).read_bytes();assert len(data)==row['component_bytes'] and hashlib.sha256(data).hexdigest()==row['component_sha256'];sdk[name][role]=data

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
prefixes=['error-context-Source','error-context-pending','error-context-Source-SDK-Source','error-context-Source-composite-provider','error-context-Source-composite-caller','error-context-composite-Source']
for stem in prefixes:assert blobs[stem+'-observed-true.wasm'].startswith(blobs[stem+'-observed-false.wasm'])
created=scopes*18+(scopes%2)*2
for observed in ['false','true']:
 assert nested(blobs[f'error-context-Source-SDK-composed-observed-{observed}.wasm'])==[sdk['wit-error-context-controls']['provider'],blobs[f'error-context-Source-SDK-Source-observed-{observed}.wasm']]
 assert nested(blobs[f'error-context-composite-composed-observed-{observed}.wasm'])==[blobs[f'error-context-composite-Source-observed-{observed}.wasm'],sdk['wit-error-context-composites']['caller']]
 assert nested(blobs[f'error-context-Source-composite-composed-observed-{observed}.wasm'])==[blobs[f'error-context-Source-composite-provider-observed-{observed}.wasm'],blobs[f'error-context-Source-composite-caller-observed-{observed}.wasm']]
 expected=[f'error-context-Source observed={observed} scopes={scopes} created-local-references={scopes*2} actual-canonical-drop-calls={scopes*2} invalid-cases={scopes*3}',f'error-context-Source-SDK observed={observed} scopes-per-mode={scopes} modes=2 created-local-references={scopes*4} Source-close-invocations={scopes*6}',f'error-context-Source-composite observed={observed} scopes-per-mode={scopes} shapes=7 modes=2 payload-transports={scopes*14} provider-local-refs={created} caller-local-refs={created*2} actual-canonical-drop-calls={created*3}',f'error-context-composite observed={observed} scopes-per-supported-profile={scopes} supported-sync-profiles=5 successful-Source-calls={scopes*5} Source-local-references={scopes*8} actual-Source-canonical-drop-calls={scopes*8}',f'error-context-pending observed={observed} overlapping-pairs={scopes} local-context-refs={scopes*2} actual-canonical-context-drop-calls={scopes*2} Native-IO-operations={scopes*4}']
 for text in expected:assert text in log,text
for filename in ['error_context_source_runtime.rs','error_context_source_sdk.rs','error_context_source_composites.rs','error_context_composites.rs','error_context_pending.rs']:
 source=(p/'executed-source/crates/suss-compile/tests/support'/filename).read_text();assert 'for scope in 0..scopes' in source and 'super::context_scopes()' in source
 if scopes==10000:
  for observed in ['false','true']:
   for complete in range(1000,10000,1000):assert f'error-context-stress profile={filename} observed={observed} completed-scopes={complete} expected-scopes=10000' in log
proof=dict(head=r['head'],seconds=r['seconds'],passed=5,filtered=13,scopes=scopes,genuine_default=scopes==10000,artifacts=18,exact_Source_prefixes=6,exact_compositions=6,SDK_source_hashes=27,Native_pending_pairs=scopes*2,Native_pending_IO_operations=scopes*8,Native_Source_identity_scopes=scopes*2,Source_SDK_calls=scopes*4,Source_Source_payload_transports=scopes*28,independent_SDK_composite_calls=scopes*10,observed_Source_Source_provider_refs=created,observed_Source_Source_caller_refs=created*2,qualification='Five exact independently decoded test harnesses, original/observed scope variants, real Pending body/awaited cleanup/GC/cancellation and supported SDK profiles. Local counts and canonical buffers are not global refcounts/physical context destructors/full heaps. Unsupported SDK inputs are excluded explicitly, not counted as interop success. Not complete workspace/issue acceptance.')
(p/'stress-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
