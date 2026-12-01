from pathlib import Path
import gzip,json,re,hashlib,sys
out=Path(__file__).resolve().parent
r=json.loads(gzip.decompress((out/'command.json.gz').read_bytes()));raw=gzip.decompress((out/'command.log.gz').read_bytes());assert r['complete'] and r['exit_code']==0 and not r['changed_inputs'] and r['head_unchanged'];assert hashlib.sha256(raw).hexdigest()==r['log_sha256'];log=raw.decode();assert 'ok. 1 passed; 0 failed; 0 ignored; 0 measured; 32 filtered' in log
rows=re.findall(r'^static-export-nominal canonical=(false|true) observed=(false|true) scope=(\d+) export=(\d) invalid-before-and-after-native=4 rejected-before-native=true exact-physical-main-owner=true separate-native-type-wrappers=2 backing-drops=2 operation-drops=4 checked-Pending-GC=4 checked-return-GC=1 live=0 native-slots<=4',log,re.M)
assert len(rows)==64 and {(a,b,int(c)) for a,b,c,d in rows}=={(a,b,c) for a in ['false','true'] for b in ['false','true'] for c in range(16)};assert all(int(d)==int(c)%2 for a,b,c,d in rows)
p=json.loads((out/'artifact-identities.json').read_text());assert len(p['artifacts'])==4 and len(p['observer_prefixes'])==2;blobs={}
for row in p['artifacts']:
 data=gzip.decompress((out/(row['name']+'.wasm.gz')).read_bytes());assert len(data)==row['bytes'] and hashlib.sha256(data).hexdigest()==row['sha256'];blobs[row['name']]=data
for canonical in ['false','true']:
 stem='static-export-nominal-canonical-'+canonical+'-observed-';assert blobs[stem+'true'].startswith(blobs[stem+'false'])
proof=dict(head=r['head'],compiler=p['compiler_identities'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),configurations=4,calls=64,invalid_source_calls_rejected_before_native=256,physical_backing_drops=128,native_operation_drops=256,checked_pending_gc=256,checked_return_gc=64,actual_artifacts=4,exact_observer_prefixes=2,qualification='Different imported interfaces/resource types and independent native wrapper types; four attempted foreign-owner relays per call reject before provider entry, before/after valid relays. Correct owners remain usable and main physical id/address/wide value survive native transport. Raw label before-and-after-native means before/after the valid owning relays; both factories have already executed. Not a repeated-alias-of-one-interface generativity result, generated Rust, 10000 nominal scopes, whole-heap/RSS bound or complete workspace/review acceptance.')
(out/'nominal-provider-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
