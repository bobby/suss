#!/usr/bin/env python3
"""Fresh locked Rust resource provider and focused ordinary-async execution."""
import hashlib,json,os,pathlib,subprocess,sys
root=pathlib.Path.cwd();shared=pathlib.Path(sys.argv[1]);guest=shared/"wit-rust-guest";output=shared/"mixed-resource-fresh-rust-artifacts";output.mkdir(exist_ok=False)
core=guest/"wasm32-unknown-unknown/debug/suss_wit_rust_resource_fixture.wasm"
component=output/"fresh-rust-resource-provider.wasm"
commands=[
 ["cargo","build","--locked","--manifest-path","tests/fixtures/wit-resource-rust/Cargo.toml","--target","wasm32-unknown-unknown","--target-dir",str(guest)],
 ["cargo","run","--profile","test","--locked","-p","suss-compile","--example","wit_interop_componentize","--",str(core),str(component)],
]
for command in commands:
 print("command="+json.dumps(command),flush=True)
 result=subprocess.run(command)
 print("exit="+str(result.returncode),flush=True)
 if result.returncode:sys.exit(result.returncode)
for name,path in [("fresh-rust-resource-core",core),("fresh-rust-resource-component",component)]:
 b=path.read_bytes();print(f"artifact={name} bytes={len(b)} sha256={hashlib.sha256(b).hexdigest()}",flush=True)
env=os.environ.copy();env.update(SUSS_WIT_RUST_RESOURCE_COMPONENT=str(component),SUSS_MIXED_RESOURCE_ARTIFACT_DIR=str(output))
command=["cargo","test","-p","suss-compile","--locked","--test","compiled_wit_mixed_resources","generated_rust_resource_keeps_identity_after_move_and_ordinary_await","--","--test-threads=2","--nocapture"]
print("command="+json.dumps(command),flush=True);print("fresh-component-override="+str(component),flush=True)
result=subprocess.run(command,env=env);print("exit="+str(result.returncode),flush=True);sys.exit(result.returncode)
