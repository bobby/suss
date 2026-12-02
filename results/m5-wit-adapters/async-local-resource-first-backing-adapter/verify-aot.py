#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['exit_code']==0 and 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' in log
assert len(a['artifacts'])==16 and a['observer_prefixes']==[] and a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']
rows=re.findall(r'^public-file-aot (local-probe-(method|static|borrow|own)-canonical-(false|true)-pending-(false|true)) complete-imports=(\[[^\n]+?\]) complete-exports=(\[[^\n]+?\]) local-defining-interface=true implicit-or-explicit-handle-checked=true compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M)
assert len(rows)==16 and {v[1:4]for v in rows}=={(f,c,i)for f in ['method','static','borrow','own']for c in ['false','true']for i in ['false','true']}
assert 'public-aot-rejected'not in log
artifacts={v['name']:v for v in a['artifacts']};assert set(artifacts)=={v[0]for v in rows}

src=(p/'executed-source/crates/suss-compile/tests/portable_aot_wit_async_local_resources.rs').read_text();source=re.search(r'const SOURCE: &str = r#"(.*?)"#;',src,re.S)[1]
wit_code=src[src.index('fn wit('):src.index('fn options(')];template=json.loads(re.search(r'format!\(\s*("(?:[^"\\]|\\.)*")\s*\)',wit_code,re.S)[1])
verified=[]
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
 verified.append(dict(profile=label,source_sha256=source_hash,wit_sha256=wit_hash,artifact_sha256=artifacts[label]['sha256'],validation_only=True,runtime_cases=0))

for fragment in ['local fixture acquired a hidden provider or world type import','TypeOwner::Interface(*id)','FunctionKind::AsyncMethod(owner)','FunctionKind::AsyncStatic(owner)','FunctionKind::AsyncFreestanding','Handle::Own(owner)','Handle::Borrow(owner)']:assert fragment in src,fragment
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),public_AOT_calls=16,validated_components=16,runtime_cases=0,profiles=verified,qualification='Actual public file-AOT success after the retained preimplementation failure. Upstream local identities, complete mappings and exact reconstructed Source/WIT inputs cover methods/statics/borrowed-owning freestanding calls, named/canonical interfaces and zero/pending imports. These artifacts validate but execute no program runtime; the unregistered runtime helper is only a frozen input here. Lifetime/cleanup/cancellation/interop/default/workspace acceptance remain separate.')
(p/'aot-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({k:v for k,v in proof.items()if k!='profiles'}))
