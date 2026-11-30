#!/usr/bin/env python3
"""Link only a tiny Rust AOT driver, then capture its pre-Macro diagnostic."""
import hashlib,json,pathlib,subprocess,sys
here=pathlib.Path(__file__).resolve().parent
libs=pathlib.Path(sys.argv[1]);out=pathlib.Path(sys.argv[2]);out.mkdir(exist_ok=False)
identity=json.loads((here/"identity.json").read_text())
prereqs=[libs/"libsuss_compile-fd4e708307da021e.rlib",libs/"libsuss_reader-64630748a15a5de0.rlib",libs/"libwit_parser-cb670b6e1c10be43.rlib"]
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
before={str(p):sha(p) for p in prereqs}
print("existing-rlibs-sha256="+json.dumps(before),flush=True)
binary=out/"aot-before"
command=["rustc","+stable","--edition=2024",str(here/"driver.rs"),"-L","dependency="+str(libs),"--extern","suss_compile="+str(prereqs[0]),"--extern","suss_reader="+str(prereqs[1]),"--extern","wit_parser="+str(prereqs[2]),"-C","debuginfo=0","-o",str(binary)]
print("link-command="+json.dumps(command),flush=True)
linked=subprocess.run(command)
print("link-exit="+str(linked.returncode),flush=True)
if linked.returncode:sys.exit(linked.returncode)
print("executing-driver-sha256="+sha(binary),flush=True)
command=[str(binary),identity["expected_compiler_source_sha256"],str(here)]
print("aot-command="+json.dumps(command),flush=True)
result=subprocess.run(command)
assert before=={str(p):sha(p) for p in prereqs},"existing compiler RLIBs changed"
print("existing-rlibs-unchanged=true public-aot-exit="+str(result.returncode),flush=True)
sys.exit(result.returncode)
