#!/usr/bin/env python3
"""Build the pinned independent static-member consumer; runtime is separate."""
from pathlib import Path
import argparse,hashlib,json,shutil,subprocess
fixture=Path(__file__).resolve().parent;root=fixture.parents[2]
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--guest-target',type=Path,required=True);p.add_argument('--output',type=Path,required=True);args=p.parse_args();target=args.guest_target.resolve();out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
names=['Cargo.toml','Cargo.lock','api.wit','consumer/Cargo.toml','consumer/src/lib.rs','build.py','README.md','compose-canonical-false.wat','compose-canonical-false.wasm','compose-canonical-true.wat','compose-canonical-true.wasm']
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
sources={name:sha(fixture/name) for name in names}
def execute(command):
 print(json.dumps({'execute':command}),flush=True);subprocess.run(command,cwd=root,check=True)
execute(['cargo','build','--locked','--manifest-path',str(fixture/'Cargo.toml'),'--target','wasm32-unknown-unknown','--target-dir',str(target)])
core=target/'wasm32-unknown-unknown/debug/suss_wit_static_export_consumer_fixture.wasm';saved=out/'consumer.core.wasm';shutil.copyfile(core,saved)
component=out/'consumer.wasm';execute(['cargo','run','--profile','test','--locked','-p','suss-compile','--example','wit_interop_componentize','--',str(saved),str(component)])
assert sources=={name:sha(fixture/name) for name in names}
manifest=dict(wit_bindgen='0.61.1',target='wasm32-unknown-unknown',sources=sources,core=dict(file=saved.name,bytes=saved.stat().st_size,sha256=sha(saved)),component=dict(file=component.name,bytes=component.stat().st_size,sha256=sha(component)),qualification='Actual locked guest build and standard validated componentization. Artifact presence or component validation alone is not execution. Runtime control/default stress and composition/source identities are separate gates.')
(out/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n');print(json.dumps(manifest),flush=True)
