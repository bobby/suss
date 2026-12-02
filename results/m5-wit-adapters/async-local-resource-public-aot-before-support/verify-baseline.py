#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==101 and 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert a['artifacts']==a['observer_prefixes']==[] and a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
rows=re.findall(r'^public-file-aot (local-probe-(method|static|borrow|own)-canonical-(false|true)-pending-(false|true)) complete-imports=(\[[^\n]+?\]) complete-exports=(\[[^\n]+?\]) local-defining-interface=true implicit-or-explicit-handle-checked=true compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M)
assert len(rows)==16 and {v[1:4]for v in rows}=={(f,c,i)for f in ['method','static','borrow','own']for c in ['false','true']for i in ['false','true']}
refused=dict(re.findall(r'^public-aot-rejected label=(\S+) before-artifact=true runtime-unexecuted=true error=(.*)$',log,re.M));assert len(refused)==16
src=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_async_local_resources.rs').read_text();source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',src,re.S)[1]
wit_code=src[src.index('fn wit('):src.index('fn options(')];template=json.loads(re.search(r'format!\(\s*("(?:[^"\\]|\\.)*")\s*\)',wit_code,re.S)[1])
counts=dict(ordinary_resource_adapter=0,local_lifetime_adapter=0);verified=[]
for label,kind,c,pending,imports,exports,compiler,source_hash,wit_hash in rows:
 path='test:async-local-probe/counters@1.0.0'if c=='true'else'api'
 pause='(host/wait ticket)'if pending=='true'else'(let [gate (suss.async/completion)] (swap! gates assoc ticket gate) gate)'
 actual_source=source.replace('RESOURCE_CONTEXT',path).replace('PAUSE_BODY',pause)
 assert hashlib.sha256(actual_source.encode()).hexdigest()==source_hash
 member={'method':'inspect:async func(ticket:u32)->u64;','static':'inspect:static async func(owner:borrow<counter>,ticket:u32)->u64;'}.get(kind,'')
 function={'borrow':'inspect:async func(owner:borrow<counter>,ticket:u32)->u64;','own':'relay:async func(owner:own<counter>,ticket:u32)->own<counter>;'}.get(kind,'')
 schema=template.format(member=member,function=function,wait='import wait:async func(ticket:u32)->bool;'if pending=='true'else'',exported='counters'if c=='true'else'api:counters')
 assert hashlib.sha256(schema.encode()).hexdigest()==wit_hash
 assert json.loads(imports)==(['dropped','wait']if pending=='true'else['dropped'])
 callable={'method':'[method]counter.inspect','static':'[static]counter.inspect','borrow':'inspect','own':'relay'}[kind]
 assert json.loads(exports)==sorted(path+'#'+name for name in ['[constructor]counter','[method]counter.read',callable])
 key='ordinary_resource_adapter'if kind in ['method','static']and pending=='false'else'local_lifetime_adapter'
 expected='Portable AOT resource function adapters remain unimplemented'if key=='ordinary_resource_adapter'else'Asynchronous resource function lifetimes remain unimplemented for local resource declarations'
 assert expected in refused[label];counts[key]+=1
 verified.append(dict(profile=label,source_sha256=source_hash,wit_sha256=wit_hash,actual_diagnostic=refused[label]))
assert counts==dict(ordinary_resource_adapter=4,local_lifetime_adapter=12)
for fragment in ['local fixture acquired a hidden provider or world type import','TypeOwner::Interface(*id)','FunctionKind::AsyncMethod(owner)','FunctionKind::AsyncStatic(owner)','FunctionKind::AsyncFreestanding','Handle::Own(owner)','Handle::Borrow(owner)']:assert fragment in src,fragment
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),actual_public_AOT_calls=16,actual_refusals=counts,components=0,runtime_cases=0,source_and_WIT_reconstructed_against_actual_hashes=verified,qualification='Actual preimplementation public file-AOT refusal after upstream kinds/implicit receivers/local defining contexts/complete mappings are checked. Four no-pending-import method/static cases stop at the ordinary adapter gate, twelve at the local lifetime gate. No component/program runtime executes; these diagnostics do not establish deeper lifetime behavior or encoding/runtime success.')
(p/'baseline-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='source_and_WIT_reconstructed_against_actual_hashes'}))
