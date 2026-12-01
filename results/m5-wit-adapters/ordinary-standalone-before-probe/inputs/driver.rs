use std::{future::Future, pin::pin, task::{Context,Poll,Waker}, time::{Duration,Instant}};
use suss_compile::portable_aot::{AotOptions,compile_file_with_options};
use wasmtime::{Config,Engine,Store,AsContextMut,component::{Component,Linker}};
fn drive<T,F:Future<Output=wasmtime::Result<T>>>(f:F)->wasmtime::Result<T> {let mut f=pin!(f);let mut cx=Context::from_waker(Waker::noop());let end=Instant::now()+Duration::from_secs(35);loop {match f.as_mut().poll(&mut cx){Poll::Ready(v)=>return v,Poll::Pending=>{if Instant::now()>=end{return Err(wasmtime::Error::msg("host probe deadline"))}std::thread::yield_now();}}}}
fn main(){
 let out=std::path::PathBuf::from(std::env::args_os().nth(1).expect("output directory"));std::fs::create_dir_all(&out).unwrap();
 println!("compiler-source-sha256={}",suss_compile::compiler_source_sha256());assert_eq!(suss_compile::compiler_source_sha256(),"efa101b1e3dbc15faf87a8d72bf03478a177c53a56b60ec54b6711f9ccd896a6","probe must link the current compiler library");
 let wit=out.join("api.wit");std::fs::write(&wit,"package test:ordinary-standalone@1.0.0; world api {export run:async func(value:u64)->u64; export signal:func(value:u64)->bool;}").unwrap();
 let mut config=Config::new();config.wasm_gc(true).wasm_function_references(true).wasm_tail_call(true).wasm_exceptions(true).wasm_component_model_async(true).wasm_component_model_implements(true).wasm_component_model_async_stackful(false).wasm_component_model_more_async_builtins(true).consume_fuel(true).cranelift_opt_level(wasmtime::OptLevel::None);
 let engine=Engine::new(&config).unwrap();let mut failures=0;
 for (name,body) in [("plain","value"),("nested-future","(future (await (future value)))"),("manual-completion","(future (let [gate (suss.async/completion)] (set! held gate) (+ value (await gate))))")] {
  let source=out.join(format!("{name}.sus"));std::fs::write(&source,format!("(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]])) (def held nil) (def ^:export run (fn [value] {body})) (def ^:export signal (fn [value] (if (nil? held) false (suss.async/resolve! held value))))")).unwrap();
  let bytes=match compile_file_with_options(&source,&wit,Some("api"),&[],&AotOptions::default()){Ok(bytes)=>bytes,Err(error)=>{println!("case={name} phase=public-AOT outcome=ERROR error={error}");failures+=1;continue;}};
  let artifact=out.join(format!("{name}.wasm"));std::fs::write(&artifact,&bytes).unwrap();println!("case={name} artifact={} bytes={}",artifact.display(),bytes.len());
  let component=match Component::new(&engine,&bytes){Ok(c)=>c,Err(error)=>{println!("case={name} phase=Wasmtime-validation outcome=ERROR error={error:#}");failures+=1;continue;}};
  assert_eq!(component.component_type().imports(&engine).count(),0);let mut store=Store::new(&engine,());store.set_fuel(100_000_000).unwrap();let instance=match drive(Linker::new(&engine).instantiate_async(&mut store,&component)){Ok(instance)=>instance,Err(error)=>{drop(store);println!("case={name} phase=initialization outcome=ERROR Store-consumed=true error={error:#}");failures+=1;continue;}};
  let run=instance.get_typed_func::<(u64,),(u64,)>(&mut store,"run").unwrap();let signal=instance.get_typed_func::<(u64,),(bool,)>(&mut store,"signal").unwrap();
  let result=if name=="manual-completion" {
   drive(store.run_concurrent(async |accessor| {
    let mut request=pin!(run.call_concurrent(accessor,(73,)));let mut signalled=false;
    std::future::poll_fn(|cx|{match request.as_mut().poll(cx){Poll::Ready(result)=>Poll::Ready(result),Poll::Pending=>{
     if !signalled {match accessor.with(|mut access|signal.call(access.as_context_mut(),(4,))){Ok((done,))=>signalled=done,Err(error)=>return Poll::Ready(Err(error))}}
     cx.waker().wake_by_ref();Poll::Pending
    }}}).await
   })).and_then(|result|result)
  }else{drive(run.call_async(&mut store,(73,)))};
  // Every error consumes the entire failed Store before any Rust-only report.
  drop(store);
  let expected=if name=="manual-completion" {77}else{73};
  match result {Ok((value,)) if value==expected=>println!("case={name} phase=runtime outcome=PASS value={value} expected={expected} no-imports=true"),Ok((value,))=>{println!("case={name} phase=runtime outcome=WRONG value={value} expected={expected}");failures+=1;},Err(error)=>{println!("case={name} phase=runtime outcome=ERROR Store-consumed=true error={error:#}");failures+=1;}}
 }
 println!("probe-complete failures={failures}; independent cases, no failed-Store recovery or diagnostic guest calls");if failures!=0{std::process::exit(1)}
}
