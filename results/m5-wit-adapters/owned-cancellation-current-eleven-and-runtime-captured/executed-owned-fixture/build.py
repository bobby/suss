#!/usr/bin/env python3
"""Rebuild independent guests, preserving core/component/source identities."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess

fixture = Path(__file__).resolve().parent
root = fixture.parents[2]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--guest-target', type=Path, default=root/'target/probe/wit-rust-guest')
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
target, output = args.guest_target.resolve(), args.output.resolve()
output.mkdir(parents=True, exist_ok=True)
source_names = ['Cargo.toml', 'Cargo.lock', 'api.wit', 'app.sus', 'build.py',
                'provider/Cargo.toml', 'provider/src/lib.rs',
                'consumer/Cargo.toml', 'consumer/src/lib.rs']
def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
sources = {name: sha(fixture/name) for name in source_names}
def execute(command):
    print(json.dumps({'execute': command}), flush=True)
    subprocess.run(command, cwd=root, check=True)
execute(['cargo', 'build', '--locked', '--manifest-path', str(fixture/'Cargo.toml'),
         '--target', 'wasm32-unknown-unknown', '--target-dir', str(target)])
components, cores = {}, {}
for role in ['provider', 'consumer']:
    core = target/'wasm32-unknown-unknown/debug'/f'suss_wit_standalone_owned_{role}_fixture.wasm'
    saved = output/f'{role}.core.wasm'
    shutil.copyfile(core, saved)
    cores[role] = {'file': saved.name, 'bytes': saved.stat().st_size, 'sha256': sha(saved)}
    component = output/f'{role}.wasm'
    execute(['cargo', 'run', '--profile', 'test', '--locked', '-p', 'suss-compile',
             '--example', 'wit_interop_componentize', '--', str(saved), str(component)])
    components[role] = {'file': component.name, 'bytes': component.stat().st_size,
                        'sha256': sha(component)}
assert sources == {name: sha(fixture/name) for name in source_names}, 'source changed during build'
manifest = {'wit_bindgen': '0.61.1', 'target': 'wasm32-unknown-unknown',
            'sources': sources, 'components': components, 'cores': cores,
            'qualification': 'Actual locked builds and standard validated componentization; execution is a separate gate.'}
(output/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
print(json.dumps(manifest), flush=True)
