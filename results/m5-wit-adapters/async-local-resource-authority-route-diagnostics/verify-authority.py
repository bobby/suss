from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent;subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs']
summary=re.findall(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out',log);assert len(summary)==1
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446'] and not a['artifacts'] and not a['observer_prefixes']
rows=re.findall(r'^local-resource-authority profile=(method|static|borrow|own) canonical=(false|true) pending=(false|true) positive-Macro-witness=true invalid-cases=4 before-user-effects=true Source-sha256=([a-f0-9]{64}) WIT-sha256=([a-f0-9]{64}) runtime-execution=false$',log,re.M)
assert len(rows)==16 and {tuple(v[:3])for v in rows}=={(profile,c,pending)for profile in ['method','static','borrow','own']for c in ['false','true']for pending in ['false','true']}
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_authority.rs').read_text();effect=json.loads(re.search(r'const EFFECT: &str\s*=\s*("(?:\\.|[^"\\])*");',source,re.S)[1])
for profile,canonical,pending,sh,wh in rows:
 member={'method':'inspect:async func(ticket:u32)->u64;','static':'inspect:static async func(owner:borrow<counter>,ticket:u32)->u64;','borrow':'','own':''}[profile]
 function={'method':'','static':'','borrow':'inspect:async func(owner:borrow<counter>,ticket:u32)->u64;','own':'relay:async func(owner:own<counter>,ticket:u32)->own<counter>;'}[profile]
 exported='counters'if canonical=='true'else'api:counters';wait='import wait:async func(ticket:u32)->bool;'if pending=='true'else''
 schema=f'package test:async-local-probe@1.0.0;\ninterface counters {{resource counter {{constructor(value:u64);read:func()->u64;{member}}} {function}}}\nworld api {{import dropped:func(value:u64);{wait}export {exported};}}'
 assert hashlib.sha256(effect.encode()).hexdigest()==sh and hashlib.sha256(schema.encode()).hexdigest()==wh
assert re.findall(r'^local-resource-authority positive-witnesses=16 invalid-cases=64 compiler-source-sha256=([a-f0-9]{64}) runtime-execution=false$',log,re.M)==a['compiler']
compact=lambda s:re.sub(r'\s+','',s)
for text in ['!error.contains("Compiled macro expansion failed")','Symbol::namespaced("suss.resource","create")','!pending&&!matches!(profile,Profile::Own)','assert_eq!((positives,negatives),(16,64))']:
 assert compact(text)in compact(source),text
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),passed=1,filtered=int(summary[0]),profiles=16,positive_user_Macro_witnesses=16,invalid_selected_mapping_or_authority_cases=64,independently_reconstructed_Source_WIT_profiles=16,artifacts=0,program_runtime_cases=0,qualification='Actual compiled Macro expansion witnesses for supported local method/static/freestanding borrowed/owning signatures through named/canonical interfaces with/without selected async imports. Four invalid mapping/protected-creation cases per profile reject before user Macro effects. Standalone ordinary versus pending/owning diagnostic routes are asserted explicitly. Phase-only evidence; no program runtime/resource lifetime/stress/full-workspace/issue/review acceptance inferred.')
(p/'authority-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
