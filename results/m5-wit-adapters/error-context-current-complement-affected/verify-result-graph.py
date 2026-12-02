from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test result_graph::recursive_results_retire_raw_and_ready_contexts_with_pending_sibling ... ok' in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-graph-')];assert len(rows)==60
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_result_graph.rs').read_text()
def const(name):return re.search('const '+name+r': &str = r#"(.*?)"#;',helper,re.S)[1]

def uleb(data,at):
 n=shift=0
 while True:
  b=data[at];at+=1;n|=(b&127)<<shift
  if b<128:return n,at
  shift+=7;assert shift<35

def sections(data):
 at=8;result=[]
 while at<len(data):
  kind=data[at];size,start=uleb(data,at+1);end=start+size;assert end<=len(data);result.append((kind,data[start:end]));at=end
 return result

def wrapper_proof(old,new):
 a,b=sections(old),sections(new);assert len(b)==len(a)+3
 oldmodules=[d for i,d in a if i==1];newmodules=[d for i,d in b if i==1];assert newmodules[:-1]==oldmodules and len(newmodules)==len(oldmodules)+1
 lift=max(i for i,(kind,data) in enumerate(a) if kind==8)
 assert [i for i,d in b[lift:lift+3]]==[1,2,6]
 assert b[:lift]==a[:lift] and b[lift+4:]==a[lift+1:] and b[lift+3][0]==8
for mixed in [False,True]:
 flag=str(mixed).lower()
 schema=const('SCHEMA').replace('@RESOURCE@','resource counter {constructor(wide:u64);read:func()->u64;identity:func()->u32;}' if mixed else '').replace('@RESULT@','record returned {packet:packet,owner:own<counter>}' if mixed else 'type returned=packet;')
 provider=const('PROVIDER').replace('@RESOURCE_FUNCTIONS@',const('RESOURCE_FUNCTIONS') if mixed else '').replace('@MAKE_RESOURCE@','(make wide)' if mixed else 'nil').replace('@RETURNED@','{:packet packet :owner owner}' if mixed else 'packet')
 caller=const('CALLER').replace('@PACKET@','(:packet value)' if mixed else 'value').replace('@READ_RESOURCE@','(check (= (:wide p) (host/read (:owner value)))) (check (= ticket (host/identity (:owner value))))' if mixed else '').replace('@CLOSE_RESOURCE@','(suss.resource/close! (:owner value)) (check (try (suss.resource/close! (:owner value)) false (catch :default error true)))' if mixed else '').replace('@LATE@',const('OWNED_LATE') if mixed else const('SHARED_LATE'))
 for role,source in [('provider',provider),('caller',caller)]:
  stem=f'error-context-graph-mixed-{flag}-{role}'
  for suffix,data in [('sus',source.encode()),('wit',schema.encode())]:
   assert (p/'public-aot-inputs'/(stem+'.'+suffix)).read_bytes()==data
   assert hashlib.sha256(data).hexdigest() in log
  assert '@RESOURCE' not in source and '@LATE@' not in source
 production=[blobs[f'error-context-graph-mixed-{flag}-{role}-production.wasm'] for role in ['provider','caller']]
 for mode in ['claim','raw-cancel','ready-cancel','ready-retain']:
  base=blobs[f'error-context-graph-mixed-{flag}-{mode}-caller-base.wasm']
  if mode=='raw-cancel':wrapper_proof(production[1],base)
  else:assert base==production[1]
  for observed in [False,True]:
   obs=str(observed).lower();prefix=f'error-context-graph-mixed-{flag}-{mode}-observed-{obs}'
   provider,caller,composed=[blobs[prefix+'-'+part+'.wasm'] for part in ['provider','caller','composed']]
   if observed:assert provider.startswith(production[0]) and caller.startswith(base)
   else:assert provider==production[0] and caller==base
   assert [d for i,d in sections(composed) if i==4]==[provider,caller]
   matching=[line for line in log.splitlines() if line.startswith(f'error-context-result-graph mixed={flag} mode={mode} observed={obs} Native-target=')];assert len(matching)==1;line=matching[0]
   assert 'Pending-sibling-survives=true whole-healthy-Store-consumed-before-Native-assertions=true' in line
   assert 'target-leaves=4 sibling-leaves=2' in line
   assert 'Native-sibling=Ok((9223372036854777509, 9223372036854775778, "sibling:雪'+chr(92)+'0λ🦀", 2))' in line
   assert 'target-inspect=Err("closed")' in line
   assert ('lifecycle=(2, 2)' if mixed else 'lifecycle=(0, 0)') in line
   assert ('Native-target=Ok((18446744073709551584, -9223372036854775791, "target:λ🦀'+chr(92)+'0雪", 4))' if mode=='claim' else 'Native-target=Err("cancelled")') in line
   if mode.startswith('ready-') and (not mixed or mode=='ready-retain'):assert 'Native-late=Some(Ok((18446744073709551584, -9223372036854775791, "target:λ🦀'+chr(92)+'0雪", 4)))' in line
   expected=[8589934592,2,0,17179869184 if mode=='raw-cancel' else 34359738368,8,0] if observed else []
   assert f'final-context-counters={expected}' in line
assert 'life == if mixed { (2, 1) } else { (0, 0) }' in helper
assert helper.index('drop(store);\n            println!')<helper.index('assert_eq!(\n                target,')
proof=dict(head=r['head'],seconds=r['seconds'],actual_Store_variants=16,actual_overlapping_pairs=16,Source_components_per_variant=2,Source_WIT_reconstructed=8,retained_artifacts=60,exact_Source_compositions=16,observer_prefix_relations=16,raw_callback_wrappers=2,all_original_cores_unchanged=True,graph_context_leaves_target=4,graph_context_leaves_sibling=2,Source_destructors_mixed_total=16,observed_provider_canonical_context_drops=16,observed_caller_canonical_context_drops=64,qualification='Fixed original/observed recursive and mixed Source-owned resource controls, including creator cancellation versus normal creator retention after child cancellation. Provider-stage controls explicitly drive Ready observation; earlier caller-only timeouts remain failed evidence. Source backing identity/destructors are not Native Box addresses. Local wrapper/drop counters are not global context refcounts or physical context destructors. No default stress/full-workspace acceptance inferred.')
(p/'result-graph-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
