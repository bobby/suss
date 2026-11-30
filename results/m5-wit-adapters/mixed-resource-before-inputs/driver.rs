use std::path::Path;
use suss_compile::portable_aot::{AotOptions,AsyncImportMapping,compile_file_with_options};
use suss_reader::Symbol;
fn main(){
 let args=std::env::args().collect::<Vec<_>>();
 let expected=&args[1];
 let actual=suss_compile::compiler_source_sha256();
 println!("compiled-library-source-sha256={actual}");
 assert_eq!(actual,expected,"must use the exact current compiler implementation");
 let dir=Path::new(&args[2]);
 let options=AotOptions{
  exports:vec![("run".into(),Symbol::namespaced("app","run"))],
  imports:[("storage#[constructor]counter","open"),("storage#[method]counter.read","read"),("storage#[method]counter.identity","identity"),("storage#[static]counter.echo","echo")].into_iter().map(|(path,name)|(path.into(),Symbol::namespaced("host",name))).collect(),
  async_imports:vec![AsyncImportMapping{wit_name:"wait".into(),source:Symbol::namespaced("host","wait")}],..Default::default()};
 println!("public-file-aot=positive-resource-await-profile imports=4sync+1async exports=1async");
 let result=compile_file_with_options(&dir.join("app.sus"),&dir.join("api.wit"),Some("api"),&[],&options);
 match result {Ok(bytes)=>{println!("compiled component bytes={}",bytes.len());},Err(error)=>{eprintln!("public-file-aot-error={error}");std::process::exit(1)}}
}
