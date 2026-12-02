from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test returned::ready_context_remains_shared_after_waiting_child_cancellation ... ok' in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-ready-')];assert len(rows)==5
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_returned.rs').read_text()
wit=re.search(r'const WIT: &str = r#"(.*?)"#;',helper,re.S)[1]
for role,const in [('provider','PROVIDER'),('caller','READY_CALLER')]:
 source=re.search('const '+const+r': &str = r#"(.*?)"#;',helper,re.S)[1]
 for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
  assert (p/'public-aot-inputs'/(f'error-context-ready-{role}.'+suffix)).read_bytes()==data
  assert hashlib.sha256(data).hexdigest() in log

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
for role in ['provider','caller']:
 assert blobs[f'error-context-ready-{role}-observed.wasm'].startswith(blobs[f'error-context-ready-{role}-production.wasm'])
composed=blobs['error-context-ready-composed.wasm'];assert [d for i,d in sections(composed) if i==4]==[blobs['error-context-ready-provider-observed.wasm'],blobs['error-context-ready-caller-observed.wasm']]
assert 'before=[4294967296, 1, 0, 8589934593, 1, 0]' in log
assert 'after=[4294967296, 1, 0, 8589934592, 2, 0]' in log
for text in ['original-call=Err("cancelled")','real-Pending-before-release=true','Ready-before-child-cancel=true','Ready-cancel-false=true','duplicate-child-cancel-false=true','shared-identical=true','duplicate-close-noop=true','both-aliases-closed=true','whole-healthy-Store-consumed-before-Native-assertions=true']: assert text in log
source=re.search(r'const READY_CALLER: &str = r#"(.*?)"#;',helper,re.S)[1]
assert '(await @request) second (await @request)' in source and '(identical? first second)' in source
assert 'yield_driver_once().await;' in helper
label=next(line for line in helper.splitlines() if 'let label = "shared-Ready:' in line)
assert label[label.index('🦀')+1:label.index('雪')]==chr(92)+'0'
assert 'Native-decoded-multi-await=Ok("shared-Ready:λ🦀'+chr(92)+'0雪")' in log
trace=helper.index('"error-context-ready original-call=');drop=helper.rfind('drop(store);',0,trace);assert drop>=0 and drop<trace<helper.index('assert_eq!(result, Err("cancelled".into()))')
proof=dict(head=r['head'],seconds=r['seconds'],artifacts=5,Source_WIT_reconstructed=4,exact_Source_prefixes=2,exact_Source_compositions=1,actual_externally_Pending_provider=True,actual_Ready_before_child_cancel=True,late_multi_await_shared_identical_wrapper=True,original_and_provider_closed_before_late_await=True,local_live_final=0,canonical_buffers_final=0,qualification='One focused observed two-Source fixture with exact Native Unicode/NUL result. Ordinary shared Ready behavior, first terminal wins, duplicate cancellation/close and both alias closure verified. No mixed/nested/stress/full-workspace or global refcount acceptance inferred.')
(p/'ready-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
