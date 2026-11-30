#!/usr/bin/env python3
"""Independent rustc output only: shared Cargo/cache/JIT writer stays untouched."""
import hashlib,json,os,pathlib,subprocess,sys
here=pathlib.Path(__file__).resolve().parent;root=here.parents[2]
mode,libs_path,out_path=sys.argv[1:];assert mode in ['check','before'];libs=pathlib.Path(libs_path);out=pathlib.Path(out_path);out.mkdir(exist_ok=False)
selected={'suss_compile':'eacd3b495e585863','suss_reader':'2d4228b357890f9a','wit_parser':'a3b3609ada01b1b6','wasmtime':'6dac808114cae8a2','wasmparser':'d54bd7dcfed2f0c3','wasm_encoder':'0ca795981cba27c6','sha2':'d441a6c9559b3a5d','tempfile':'57d9f0a978200b91'}
if mode=='before':selected={k:selected[k] for k in ['suss_compile','suss_reader','wit_parser']}
prereqs={k:libs/f'lib{k}-{v}.rlib' for k,v in selected.items()}
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
before={str(p):sha(p) for p in prereqs.values()};print('existing-rlibs-sha256='+json.dumps(before),flush=True)
source=root/'crates/suss-compile/tests/compiled_wit_async_owned_resources.rs' if mode=='check' else here/'driver.rs';binary=out/('fixture.rmeta' if mode=='check' else 'before-driver')
command=['rustc','+stable','--edition=2024',str(source),'-L','dependency='+str(libs),'-C','debuginfo=0','-o',str(binary)]
if mode=='check':command.extend(['--test','--emit=metadata'])
for name,p in prereqs.items():command.extend(['--extern',name+'='+str(p)])
env=os.environ.copy();env['CARGO_MANIFEST_DIR']=str(root/'crates/suss-compile')
print('rustc-command='+json.dumps(command),flush=True);result=subprocess.run(command,env=env)
print('rustc-exit='+str(result.returncode),flush=True)
if result.returncode:sys.exit(result.returncode)
print('actual-rustc-output-sha256='+sha(binary),flush=True)
if mode=='before':
 identity=json.loads((here/'identity.json').read_text());command=[str(binary),identity['expected_compiler_source_sha256'],str(here)];print('public-aot-command='+json.dumps(command),flush=True);result=subprocess.run(command,env=env)
assert before=={str(p):sha(p) for p in prereqs.values()},'shared RLIBs changed during read-only reuse'
print('existing-rlibs-unchanged=true; metadata-only='+str(mode=='check')+'; actual-exit='+str(result.returncode),flush=True)
sys.exit(result.returncode)
