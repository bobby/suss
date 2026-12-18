#!/usr/bin/env python3
"""Locked unmodified pinned SDK build; runtime acceptance remains separate."""
import argparse,hashlib,json,subprocess
from pathlib import Path
fixture=Path(__file__).resolve().parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--compiler-root',required=True,type=Path)
parser.add_argument('--guest-target',required=True,type=Path)
parser.add_argument('--output',required=True,type=Path)
a=parser.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=True);root=a.compiler_root.resolve()
paths=['Cargo.toml','Cargo.lock','api.wit','caller/Cargo.toml','caller/src/lib.rs','source.sus','README.md','build.py','license-provenance.json']+sorted(str(p.relative_to(fixture))for p in (fixture/'licenses').iterdir()if p.is_file())
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
sources={name:sha(fixture/name)for name in paths}
def run(command):
 print(json.dumps({'execute':command}),flush=True);subprocess.run(command,cwd=root,check=True)
run(['cargo','build','--locked','--manifest-path',str(fixture/'Cargo.toml'),'--target','wasm32-unknown-unknown','--target-dir',str(a.guest_target.resolve())])
core=a.guest_target.resolve()/'wasm32-unknown-unknown/debug/suss_wit_future_reader_caller.wasm';saved=out/'caller.core.wasm';saved.write_bytes(core.read_bytes());component=out/'caller.wasm'
run(['cargo','run','--profile','test','--locked','-p','suss-compile','--example','wit_interop_componentize','--',str(saved),str(component)])
assert sources=={name:sha(fixture/name)for name in paths}
r={'generator':'unmodified wit-bindgen=0.61.1; locked standard wit-component','source_hashes':sources,'artifacts':{'caller':{'core_bytes':saved.stat().st_size,'core_sha256':sha(saved),'component_bytes':component.stat().st_size,'component_sha256':sha(component)}},'qualification':'Actual locked Rust build and standard componentization only. No Suss component/public typed-future runtime support or lifecycle acceptance is implied.'}
(out/'manifest.json').write_text(json.dumps(r,indent=2)+'\n');print(json.dumps(r),flush=True)
