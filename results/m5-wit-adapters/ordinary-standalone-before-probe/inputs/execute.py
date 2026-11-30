import hashlib,json,subprocess,sys
from pathlib import Path
probe=Path(__file__).resolve().parent
root=probe.parents[2]
# Fixed library identities from the sole Cargo writer's current host profile.
target=root/'target/probe/cargo'
libs={'suss_compile':target/'debug/deps/libsuss_compile-eacd3b495e585863.rlib','wasmtime':target/'debug/deps/libwasmtime-6dac808114cae8a2.rlib'}
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
inputs=[Path(__file__).resolve(),probe/'driver.rs',*libs.values()]
before={str(p):sha(p) for p in inputs}
command=['rustc','+stable','--edition=2024',str(probe/'driver.rs'),'-o',str(probe/'driver'),'-L',f'dependency={target}/debug/deps']
for name,path in libs.items():command+=['--extern',f'{name}={path}']
for path in sorted((target/'debug/build').glob('*/out')):command+=['-L',f'native={path}']
print(json.dumps({'phase':'compile-probe-driver','command':command,'input_sha256':before}),flush=True)
build=subprocess.run(command)
if build.returncode:sys.exit(build.returncode)
print(json.dumps({'phase':'execute-probe-driver','driver_sha256':sha(probe/'driver'),'qualification':'Direct public-AOT and Wasmtime execution using the current cached compiler; no source files in the frozen published branch are modified.'}),flush=True)
result=subprocess.run([str(probe/'driver'),str(probe/'artifacts')])
after={str(p):sha(p) for p in inputs}
assert before==after,'Probe input/library changed during execution'
artifacts={p.name:{'bytes':p.stat().st_size,'sha256':sha(p)} for p in (probe/'artifacts').iterdir() if p.is_file()}
manifest={'inputs':before,'driver_sha256':sha(probe/'driver'),'exit_code':result.returncode,'inputs_unchanged':True,'artifacts':artifacts,'qualification':'Probe outcomes in raw stdout distinguish plain control, nested source futures and manually completed source future. Nonzero exit preserves unsupported/wrong outcomes; no success or lifetime/stress/workspace claim is inferred from an encoded artifact.'}
(probe/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
print(json.dumps(manifest),flush=True)
sys.exit(result.returncode)
