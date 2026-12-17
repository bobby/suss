#!/usr/bin/env python3
"""Build the pinned composite-context caller; runtime acceptance is separate."""
import argparse,hashlib,json,subprocess
from pathlib import Path
fixture=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--compiler-root',required=True,type=Path)
parser.add_argument('--guest-target',required=True,type=Path)
parser.add_argument('--output',required=True,type=Path)
args=parser.parse_args()
root=args.compiler_root.resolve()
out=args.output.resolve()
out.mkdir(parents=True,exist_ok=True)
assert (fixture/'Cargo.lock').is_file(),'create the actual pinned lock graph before --locked build'
paths=['Cargo.toml','Cargo.lock','api.wit','caller/Cargo.toml','caller/src/lib.rs','probe/Cargo.toml','probe/src/lib.rs','probe.wit','README.md','build.py','license-provenance.json']
paths+=sorted(str(p.relative_to(fixture))for p in (fixture/'licenses').glob('*')if p.is_file())
paths+=['context-argument-retention.patch','generator-provenance.json']
paths+=sorted(str(p.relative_to(fixture))for p in (fixture/'vendor').rglob('*')if p.is_file())
assert len(paths)>8,'retain exact upstream licenses before build'
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
sources={name:sha(fixture/name)for name in paths}
def execute(command):
 print(json.dumps(dict(execute=command)),flush=True)
 subprocess.run(command,cwd=root,check=True)
execute(['cargo','build','--locked','--manifest-path',str(fixture/'Cargo.toml'),'--target','wasm32-unknown-unknown','--target-dir',str(args.guest_target.resolve())])
artifacts={}
for role in ['caller','probe']:
 name=f'suss_wit_error_context_composite_{role}.wasm'
 core=args.guest_target.resolve()/'wasm32-unknown-unknown/debug'/name
 saved=out/(role+'.core.wasm')
 saved.write_bytes(core.read_bytes())
 component=out/(role+'.wasm')
 execute(['cargo','run','--profile','test','--locked','-p','suss-compile','--example','wit_interop_componentize','--',str(saved),str(component)])
 artifacts[role]=dict(core_bytes=saved.stat().st_size,core_sha256=sha(saved),component_bytes=component.stat().st_size,component_sha256=sha(component))
assert sources=={name:sha(fixture/name)for name in paths}
record=dict(generator='wit-bindgen=0.61.1; development-only argument-retention patch; locked standard wit-component',source_hashes=sources,artifacts=artifacts,qualification='Actual locked SDK Rust build and standard componentization only. The caller contains no Suss. Source composition and actual sync/async composite execution are separate; encoding and validation prove no runtime lifetime, identity, global-refcount or stress contract. Patched bindings are qualified separately from the unchanged stock SDK baseline.')
(out/'manifest.json').write_text(json.dumps(record,indent=2)+'\n')
print(json.dumps(record),flush=True)
