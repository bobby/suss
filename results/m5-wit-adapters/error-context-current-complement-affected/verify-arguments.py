from pathlib import Path
import gzip,hashlib,json,re,subprocess,sys
p=Path(__file__).resolve().parent
subprocess.run([sys.executable,str(p/'verify-bytes.py')],check=True)
r=json.loads(gzip.decompress((p/'command.json.gz').read_bytes()));assert r['exit_code']==0
log=gzip.decompress((p/'command.log.gz').read_bytes()).decode();assert 'test arguments::invalid_context_inputs_preserve_source_order_before_transfer_allocation_and_provider_effects ... ok' in log
rows=[row for row in json.loads((p/'artifact-identities.json').read_text())['artifacts'] if row['name'].startswith('error-context-arguments-')];assert len(rows)==10
blobs={row['name']:gzip.decompress((p/'artifacts'/(row['name']+'.gz')).read_bytes()) for row in rows}
for row in rows:assert f"artifact={row['name'][:-5]} bytes={row['bytes']} sha256={row['sha256']}" in log
helper=(p/'executed-source/crates/suss-compile/tests/support/error_context_arguments.rs').read_text()
wit=re.search(r'const WIT: &str = r#"(.*?)"#;',helper,re.S)[1]
for role,const in [('provider','PROVIDER'),('caller','CALLER')]:
 source=re.search('const '+const+r': &str = r#"(.*?)"#;',helper,re.S)[1]
 for suffix,data in [('sus',source.encode()),('wit',wit.encode())]:
  assert (p/'public-aot-inputs'/(f'error-context-arguments-{role}.'+suffix)).read_bytes()==data
  assert hashlib.sha256(data).hexdigest() in log

def uleb(data,at):
 n=shift=0
 while True:
  b=data[at];at+=1;n|=(b&127)<<shift
  if b<128:return n,at
  shift+=7;assert shift<35

def enc(n):
 out=bytearray()
 while n>=128:out.append((n&127)|128);n>>=7
 out.append(n);return bytes(out)

def sections(data):
 at=8;result=[]
 while at<len(data):
  kind=data[at];size,start=uleb(data,at+1);end=start+size;assert end<=len(data);result.append((kind,data[start:end]));at=end
 return result

def bodies(data):
 n,at=uleb(data,0);out=[]
 for _ in range(n):
  size,at=uleb(data,at);out.append(data[at:at+size]);at+=size
 assert at==len(data);return out

def exports(data):
 n,at=uleb(data,0);out={}
 for _ in range(n):
  size,at=uleb(data,at);name=data[at:at+size].decode();at+=size;kind=data[at];index,at=uleb(data,at+1);out[name]=(kind,index)
 assert at==len(data);return out

def allocator_proof(before,after):
 old,new=sections(before),sections(after);assert len(new)==len(old)+4
 changes=[(a,b) for a,b in zip(old,new[:len(old)]) if a!=b];assert len(changes)==1 and changes[0][0][0]==changes[0][1][0]==1
 a,b=map(sections,[changes[0][0][1],changes[0][1][1]]);assert [i for i,d in a]==[i for i,d in b]
 aa,bb=dict(a),dict(b);assert 2 not in aa and set(i for (i,x),(j,y) in zip(a,b) if x!=y)=={1,3,6,7,10}
 for key in [1,3,6,7]:
  n,at=uleb(aa[key],0);m,bt=uleb(bb[key],0);assert m==n+1 and bb[key][bt:].startswith(aa[key][at:])
 oldb,newb=bodies(aa[10]),bodies(bb[10]);assert len(newb)==len(oldb)+1
 changed=[(i,x,y) for i,(x,y) in enumerate(zip(oldb,newb)) if x!=y];assert len(changed)==1
 target,x,y=changed[0];assert exports(aa[7])['cabi_realloc']==(0,target)
 counter=uleb(aa[6],0)[0];prefix=b'\x23'+enc(counter)+b'\x42\x01\x7c\x24'+enc(counter)
 locals,at=uleb(x,0)
 for _ in range(locals):
  count,at=uleb(x,at);assert x[at] in [0x7f,0x7e,0x7d,0x7c];at+=1
 assert y==x[:at]+prefix+x[at:]
 assert newb[-1]==b'\x00\x23'+enc(counter)+b'\x0b'
for role in ['provider','caller']:
 base=f'error-context-arguments-{role}'
 production=blobs[base+'-production.wasm'];readonly=blobs[base+'-readonly.wasm'];assert readonly.startswith(production)
 assert blobs[base+'-observed-false.wasm']==production
 allocator_proof(readonly,blobs[base+'-observed-true.wasm'])
for observed in ['false','true']:
 blob=blobs[f'error-context-arguments-composed-observed-{observed}.wasm'];assert [d for i,d in sections(blob) if i==4]==[blobs[f'error-context-arguments-provider-observed-{observed}.wasm'],blobs[f'error-context-arguments-caller-observed-{observed}.wasm']]
 assert f'error-context-arguments observed={observed} invalid-cases-per-mode=17 modes=2 paired-commands=68 successful-provider-entries=68 repeated-reference-leaves=3 exact-source-order=true' in log
allocation=re.findall(r'^error-context-arguments-allocation async=(false|true) kind=(\d+) invalid=(false|true) provider-delta=(\d+) caller-delta=(\d+) actual-order-code=(\d+)$',log,re.M);assert len(allocation)==68
for asynchronous in ['false','true']:
 for kind in range(17):
  pair=[row for row in allocation if row[:2]==(asynchronous,str(kind))];assert len(pair)==2 and pair[0][2]=='false' and pair[1][2]=='true'
  assert pair[0][3:5]==pair[1][3:5] and int(pair[0][3])>0 and int(pair[0][4])>0
  assert pair[0][5]=='0' and pair[1][5]==('6' if kind==16 else '27')
proof=dict(head=r['head'],seconds=r['seconds'],runtime_variants=2,invalid_kinds=17,call_modes=2,total_commands=136,rejected_invalid_attempts=68,matching_control_commands=68,successful_Source_provider_calls=136,repeated_reference_leaves_per_call=3,actual_zero_extra_invalid_canonical_allocation_pairs=34,exact_Source_readonly_prefixes=2,allocator_four_instruction_prefixes=2,exact_two_Source_compositions=2,artifacts=10,Source_WIT_reconstructed=4,qualification='Actual closed/forged/later-invalid arguments and Source throw preserve source order before provider effects/extra canonical allocations. Allocation equality is observed variant only, not zero GC allocations. Repeated builtin references remain copyable. No stress/unclaimed/full-workspace acceptance inferred.')
(p/'arguments-proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof))
