#!/usr/bin/env python3
"""Build the pinned independent caller; componentization is not runtime evidence."""
from pathlib import Path
import argparse,hashlib,json,shutil,subprocess
fixture=Path(__file__).resolve().parent;root=fixture.parents[2]
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--guest-target',type=Path,required=True);p.add_argument('--output',type=Path,required=True);args=p.parse_args();target=args.guest_target.resolve();out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
names=['Cargo.toml','Cargo.lock','api.wit','consumer/Cargo.toml','consumer/src/lib.rs','source.sus.template','README.md','build.py']
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
sources={name:sha(fixture/name)for name in names}
def execute(command):
 print(json.dumps({'execute':command}),flush=True);subprocess.run(command,cwd=root,check=True)
execute(['cargo','build','--locked','--manifest-path',str(fixture/'Cargo.toml'),'--target','wasm32-unknown-unknown','--target-dir',str(target)])
core=target/'wasm32-unknown-unknown/debug/suss_wit_async_local_owned_consumer_fixture.wasm';saved=out/'consumer.core.wasm';shutil.copyfile(core,saved);component=out/'consumer.wasm'
execute(['cargo','run','--profile','test','--locked','-p','suss-compile','--example','wit_interop_componentize','--',str(saved),str(component)])
assert sources=={name:sha(fixture/name)for name in names}
manifest=dict(generator='wit-bindgen=0.61.1; locked standard wit-component',source_hashes=sources,consumer=dict(component_bytes=component.stat().st_size,component_sha256=sha(component),core_bytes=saved.stat().st_size,core_sha256=sha(saved)),qualification='Actual locked Rust caller build and validated standard componentization only; no Rust resource provider. Actual Source-local state/lifetime/interop runtime requires separate composition/execution evidence.')
(out/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n');print(json.dumps(manifest),flush=True)
