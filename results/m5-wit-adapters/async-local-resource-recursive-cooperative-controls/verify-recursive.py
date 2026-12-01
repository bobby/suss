from pathlib import Path
import gzip,json,re,subprocess,sys,hashlib
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));a=json.loads((p/'artifact-identities.json').read_text());log=gzip.decompress((p/'command.log.gz').read_bytes()).decode()
assert r['complete']and r['head_unchanged']and not r['changed_inputs']and r['exit_code']==0
assert re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered',log)==[('1','0','0','3'),('1','0','0','4'),('2','0','0','0')]
assert len(a['artifacts'])==18 and len(a['observer_prefixes'])==8
assert a['compiler']==['a46ca88699109c6b76a701284d4586c9dd6ec045731d3c908c9910e7313ff446']
overrides=[v for v in r['command']if v.startswith('SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES=')];assert overrides==['SUSS_ASYNC_LOCAL_RECURSIVE_SCOPES=16'];n=16
rows=re.findall(r'^local-recursive static=(false|true) canonical=(false|true) pending-io=(false|true) observed=(false|true) scopes=(\d+) pairs=(\d+) Source-caller-destructors=(\d+) native-IO=(\d+) source-completions=(\d+) callback-entry-GC=(\d+) actual-post-Pending-GC=(\d+) checked-return-GC=(\d+) callee-disposals=0 recursive-options-lists-result-tuple=true exact-Unicode-NUL=true normal-typed-caught=true one-selected-local-type=true drivers=(\d+) live=0$',log,re.M)
assert len(rows)==16 and {tuple(v[:4])for v in rows}=={(s,c,i,o)for s in ['false','true']for c in ['false','true']for i in ['false','true']for o in ['false','true']}
for s,c,i,o,*fields in rows:assert list(map(int,fields))==[n,n,2*n,2*n if i=='true'else 0,0 if i=='true'else 2*n,2*n if i=='true'else 0,2*n,n,1 if o=='true'else 0]
assert log.count('local-selection member=')==2 and log.count('missing-mapping-before-Macro=true complete-mapping-reached-Macro=true')==2
source=(p/'executed-source/crates/suss-compile/tests/support/async_local_resource_recursive.rs').read_text();compact=lambda s:re.sub(r'\s+','',s)
for fragment in ['Vec<Option<ResourceAny>>','Result<(ResourceAny, String), String>','for leaf in 0..counts[i]','for leaf in 0..counts[first]','for leaf in 0..counts[last]','owners[first].resource_drop_concurrent(accessor).await?','owners[last].resource_drop_concurrent(accessor).await?','identical? (nth before index)','drop(store);','false? (suss.async/resolve! gate false)','suss.resource/await-borrows owner','n >> 32 == 2','n >> 32 == 1','assert_eq!(n >> 32, 0)']:
 assert compact(fragment)in compact(source),fragment
assert 'ResourceTable'not in source and 'table.delete'not in source
program=re.search(r'const PROGRAM: &str = r#"(.*?)"#;',source,re.S)[1]
wit_template=re.search(r'let api = format!\(\s*r#"(.*?)"#,',source,re.S)[1]
declaration=json.loads(re.search(r'let declaration = ("[^\n]+")\s*;',source)[1])
aot_rows=re.findall(r'^public-file-aot local-recursive static=(false|true) canonical=(false|true) pending-io=(false|true) local-defining-interface=true complete-imports-mapped=true complete-exports=6 compiler-source-sha256=([a-f0-9]{64}) source-sha256=([a-f0-9]{64}) wit-sha256=([a-f0-9]{64})$',log,re.M)
assert len(aot_rows)==8 and len({tuple(row[:3])for row in aot_rows})==8
for static,canonical,pending,compiler,source_hash,wit_hash in aot_rows:
 schema=wit_template.format(declaration.replace('inspect:async','inspect:static async')if static=='true'else'', ''if static=='true'else declaration, 'import wait:async func(ticket:u32)->bool;'if pending=='true'else'', 'counters'if canonical=='true'else'api:counters')
 path='test:local-recursive/counters@1.0.0'if canonical=='true'else'api'
 pause='(await (host/wait ticket))'if pending=='true'else'(let [gate (suss.async/completion)] (swap! finished assoc ticket false) (swap! gates assoc ticket gate) (when-not (true? (await gate)) (throw "local first completion changed")))'
 executed=program.replace('RESOURCE_CONTEXT',path).replace('PAUSE_BODY',pause)
 assert hashlib.sha256(schema.encode()).hexdigest()==wit_hash
 assert hashlib.sha256(executed.encode()).hexdigest()==source_hash
 assert compiler==a['compiler'][0]
leaves=lambda scope:1+(scope%5+1)//2+int(scope%2==0)
per_variant_leaves=sum(leaves(s)+leaves(s+1)for s in range(n))
proof=dict(head=r['head'],compiler=a['compiler'],seconds=r['seconds'],unchanged_inputs=len(r['inputs']),scope_mode='explicit16 override',variants=16,pairs=16*n,Source_caller_canonical_destructors=32*n,callee_caller_disposals=0,native_IO=16*n,Source_completions=16*n,wait_callback_entry_GC=16*n,Source_destructor_callback_GC=32*n,actual_post_Pending_GC=32*n,return_GC=16*n,active_and_expired_borrowed_leaves_per_variant=per_variant_leaves,total_borrowed_leaves=16*per_variant_leaves,local_backing_live_sequence=[2,1,0],local_backing_slot_bound=2,every_private_driver_retired=True,reconstructed_Source_WIT_profiles=8,artifacts=18,exact_prefixes=8,passed=4,filtered=7,qualification='Focused actual local static/freestanding recursive borrows through named/canonical defining interfaces, native Pending I/O or Source completions with zero selected async imports. Caller ownership, exact wide/Unicode/NUL values, actual Source state identity, normal/typed/caught errors, repeated nested leaves, both completion orders, active/expired views and real canonical Source destruction while sibling Pending execute. Complete corrected local/resource phase checks pass; earlier failed synchronous command remains separate. This does not certify genuine10000defaults, owning local transport, Source/canonical cancellation, independent SDK/failures, workspace, issue closure or review.')
(p/'recursive-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
