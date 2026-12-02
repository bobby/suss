#!/usr/bin/env python3
"""Bound one local capture with delegated cgroup v2 controls."""
import os,sys,subprocess,time
from pathlib import Path
if len(sys.argv)<3 or not Path('results/m5-wit-adapters/run.py').is_file():
 raise SystemExit('run from intended worktree: LABEL COMMAND...')
parent=Path('/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service')
cgroup=parent/f'suss-m5-capture-{os.getpid()}'
cgroup.mkdir()
try:
 for name,value in [('cpu.max','300000 100000'),('memory.high',str(4*1024**3)),('memory.max',str(6*1024**3))]:
  (cgroup/name).write_text(value)
  assert (cgroup/name).read_text().strip()==value
 env=os.environ.copy();env.update(RUSTUP_TOOLCHAIN='stable',CARGO_BUILD_JOBS='1',CARGO_TARGET_DIR='/home/bobby/.codex-workspaces/worktrees/ios-bc59f46b-2529-47d6-9d06-a888fafcdd03/suss/target/probe/cargo')
 def enter(): (cgroup/'cgroup.procs').write_text(str(os.getpid()))
 print(f'Bounded capture cgroup={cgroup.name} CPU=300% MemoryHigh=4GiB MemoryMax=6GiB',flush=True)
 result=subprocess.run(['python3','results/m5-wit-adapters/run.py',*sys.argv[1:]],env=env,preexec_fn=enter)
 raise SystemExit(result.returncode)
finally:
 try:cgroup.rmdir()
 except OSError:pass
