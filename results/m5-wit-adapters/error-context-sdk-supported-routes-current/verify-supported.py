from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out' in log
assert len(a['artifacts'])==9 and len(a['public_aot_input_files'])==4
fixtures={}
for name,count in [('wit-error-context-controls',13),('wit-error-context-composites',14)]:
    base=p/'executed-source/tests/fixtures'/name;m=json.loads((base/'manifest.json').read_text());assert len(m['source_hashes'])==count
    for rel,digest in m['source_hashes'].items():assert hashlib.sha256((base/rel).read_bytes()).hexdigest()==digest
    fixtures[name]={}
    for role,row in m['artifacts'].items():
        data=(base/(role+'.wasm')).read_bytes();assert len(data)==row['component_bytes'] and hashlib.sha256(data).hexdigest()==row['component_sha256'];fixtures[name][role]=data
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in a['artifacts']}
def leb(data,at):
    value=shift=0
    while True:
        byte=data[at];at+=1;value|=(byte&127)<<shift
        if byte<128:return value,at
        shift+=7;assert shift<35
def nested(blob):
    at=8;result=[]
    while at<len(blob):
        section=blob[at];size,start=leb(blob,at+1);end=start+size;assert end<=len(blob)
        if section==4:result.append(blob[start:end])
        at=end
    return result
old=fixtures['wit-error-context-controls'];new=fixtures['wit-error-context-composites']
assert nested(blobs['sdk-control-composed.wasm'])==[old['provider'],old['consumer']]
for observed in ['false','true']:
    assert nested(blobs[f'error-context-Source-SDK-composed-observed-{observed}.wasm'])==[old['provider'],blobs[f'error-context-Source-SDK-Source-observed-{observed}.wasm']]
    assert nested(blobs[f'error-context-composite-composed-observed-{observed}.wasm'])==[blobs[f'error-context-composite-Source-observed-{observed}.wasm'],new['caller']]
    assert f'error-context-composite observed={observed} scopes-per-supported-profile=16 supported-sync-profiles=5 successful-Source-calls=80 Source-local-references=128 actual-Source-canonical-drop-calls=128 SDK-copies-survive-Source-close=true complete-wide-signed-Unicode-NUL-empty-decode=true local-live-end=0 Source-buffer-end=0 SDK-source-hashes=14 unsupported-SDK-input-routes-executed=0 externally-pending-unassessed=true global-refcounts-unassessed=true' in log
    assert f'error-context-Source-SDK observed={observed} scopes-per-mode=16 modes=2 created-local-references=64 Source-close-invocations=96 independent-SDK-copies-survive-Source-close=true provider-retained-end=0 local-live-end=0 temporary-buffers-end=0 SDK-source-hashes=13 unsupported-SDK-routes-executed=0 externally-pending-unassessed=true global-refcounts-unassessed=true' in log
for prefix in ['error-context-composite-Source','error-context-Source-SDK-Source']:
    assert blobs[prefix+'-observed-true.wasm'].startswith(blobs[prefix+'-observed-false.wasm'])
reachable=['echo-direct','echo-alias','echo-record','echo-tuple','echo-list']
unsupported=['echo-direct-async','echo-alias-async','echo-record-async','echo-tuple-async','echo-list-async','echo-option','echo-option-async','echo-result','echo-result-async']
assert re.findall(r'^error-context-SDK-profile-input path=(\S+) Native-entries=1 ',log,re.M)==reachable
assert re.findall(r'^error-context-SDK-profile-input path=(\S+) Native-entries=0 ',log,re.M)==unsupported
assert 'error-context-SDK-profile-characterization reachable-inputs=5 unsupported-inputs=9 unsupported-counted-as-interop-success=false Suss-components=0' in log
assert re.findall(r'^error-context-SDK-input mode=(\d) Native-entries=1 ',log,re.M)==['0','3','4']
assert re.findall(r'^error-context-SDK-input mode=(\d) Native-entries=0 ',log,re.M)==['1','2']
assert 'positive-modes=[0,3,4] unsupported-modes=[1,2] unsupported-counted-as-interop-success=false Suss-components=0' in log
assert re.findall(r'^error-context-SDK-control mode=(\d) scopes=16 ',log,re.M)==['0','2']
assert re.findall(r'^error-context-SDK-control mode=(\d) scope=0 whole-Store-consumed-before-Native-only-error=true',log,re.M)==['1','3','4']
assert log.count('unknown handle index 1')==14
proof=dict(head=r['head'],seconds=r['seconds'],passed=5,filtered=4,artifacts=9,exact_nested_compositions=5,exact_Source_observer_prefixes=2,SDK_source_hashes=[13,14],real_composite_SDK_supported_profiles=5,scopes_per_supported_profile_per_variant=16,real_composite_Source_calls=160,observed_composite_Source_local_refs_and_drop_calls=128,Source_free_reachable_entry_controls=5,Source_free_unsupported_input_controls=9,qualification='Real SDK/Source interop for exactly five supported sync input routes and the separately scoped earlier SDK retention/construction modes. The nine input, two primitive input and three earlier return-route failures remain unsupported; a passing characterization does not make them passing interop. No global refcounts, physical destruction, externally Pending/cancellation, varied stress, full workspace or issue completion claim.')
(p/'sdk-supported-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
