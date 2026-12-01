#!/usr/bin/env python3
from pathlib import Path
import gzip,json,re,hashlib
p=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());raw=gzip.decompress((p/'command.log.gz').read_bytes());log=raw.decode()

def selected(name):return name.startswith('incoming-borrow-method-') or name.startswith('incoming-borrow-lifetime-')
a=dict(a,artifacts=[v for v in a['artifacts']if selected(v['name'])],observer_prefixes=[v for v in a['observer_prefixes']if selected(v['base'])and selected(v['observed'])])
assert len(a['artifacts'])==6 and len(a['observer_prefixes'])==3

assert r['complete'] and r['exit_code']==0 and r['head_unchanged'] and not r['changed_inputs'] and hashlib.sha256(raw).hexdigest()==r['log_sha256']
assert 'test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 50 filtered out' in log
assert a['compiler']==['379cf2cf7129f9835eff6e6c7c5def1416bb97aad399611099e600d2af899497']
blobs={row['name']:gzip.decompress((p/(row['name']+'.wasm.gz')).read_bytes()) for row in a['artifacts']};assert len(blobs)==6 and len(a['observer_prefixes'])==3
for row in a['artifacts']:assert len(blobs[row['name']])==row['bytes'] and hashlib.sha256(blobs[row['name']]).hexdigest()==row['sha256']
for row in a['observer_prefixes']:assert blobs[row['observed']].startswith(blobs[row['base']])
providers=re.findall(r'public-file-aot incoming-borrow-methods canonical=(false|true) complete-selected-imports=5 complete-selected-exports=11 implicit-AsyncMethod-receivers=true exported-aliases=2',log);assert set(providers)=={'false','true'} and len(providers)==2
rows=re.findall(r'incoming-borrow-lifetime methods=(false|true) canonical=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) caller-physical-drops=(\d+) native-IO=(\d+) checked-Pending-GC=(\d+) checked-return-GC=(\d+) borrowed-forwarding=true owner-only-waiter-API-rejected=true same-and-distinct-export-rows=true caller-ownership-preserved=true target-sibling-scopes-independent=true expired-before-native=true canonical-owner-destructor-calls=0 incoming-driver-queries-per-pair=(\d+) live=0 native-slots<=2',log)
assert len(rows)==6 and {row[:3] for row in rows}=={(m,c,o) for m,c in [('false','true'),('true','false'),('true','true')] for o in ['false','true']}
overrides=[x for x in r['command'] if x.startswith('SUSS_ASYNC_BORROWED_EXPORT_SCOPES=')];assert len(overrides)<=1
n=int(overrides[0].split('=',1)[1]) if overrides else 10000
for methods,canonical,observed,*values in rows:
 scopes,pairs,drops,io,pgc,rgc,drivers=map(int,values);assert scopes==pairs==n and n>=16 and drops==io==pgc==2*n and rgc==n
 assert drivers==(4 if methods=='true' else 2) if observed=='true' else drivers==0
counters=re.findall(r'incoming-borrow-counter methods=(false|true) canonical=(false|true) name=(\S+) live=(\d+) high-word=(\d+) expected-bound=(\d+)',log)
assert len(counters)==9
for methods,canonical,name,live,high,bound in counters:
 assert live=='0'
 expected=128 if methods=='true' else 64
 if name=='async-ownership-stats':assert int(high)==int(bound)==expected
 elif name=='canonical-stats':assert high==bound=='0'
 else:assert name=='owned-result-stats' and int(high)<=int(bound)==2
bridge=(p/'executed-source/crates/suss-compile/src/portable/command/async_bridge.rs').read_text();group=(p/'executed-source/crates/suss-compile/src/portable/command/async_import_group.rs').read_text()
assert 'const CAPACITY: i32 = 64;' in bridge and 'I64Const(i64::from(CAPACITY) << 32)' in bridge and 'body.instruction(&I64Add);' in group
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='explicit override' if overrides else 'default',scopes_per_variant=n,method_scope_pairs=4*n,method_caller_drops=8*n,method_native_IO=8*n,affected_root_scope_pairs=2*n,zero_import_scope_pairs=0,actual_artifacts=6,Source_prefixes=3,exact_method_journal_capacity=128,qualification='This profile executes within the complete native default command. Raw command and full artifact/test audit are shared; profile artifacts are explicitly selected. Native stress defaults are 10000, fixed matrices keep fixed counts. Independent generated Rust, full workspace and issue/review acceptance remain separate.')
(p/'method-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
