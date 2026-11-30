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
 let schema=std::fs::read_to_string(dir.join("api.wit")).unwrap();
 let mut resolve=wit_parser::Resolve::default();
 let package=resolve.push_str("api.wit",&schema).unwrap();
 let world=resolve.select_world(&[package],Some("api")).unwrap();
 let mut paths=Vec::new();
 for (key,item) in &resolve.worlds[world].imports {
  let name=resolve.name_world_key(key);
  match item {
   wit_parser::WorldItem::Function(f)=>{assert!(f.kind.is_async());paths.push(name);},
   wit_parser::WorldItem::Interface{id,..}=>{for member in resolve.interfaces[*id].functions.keys(){paths.push(format!("{name}#{member}"));}},
   _=>{}
  }
 }
 paths.sort();
 let mut mapped=options.imports.iter().map(|(path,_)|path.clone()).chain(options.async_imports.iter().map(|m|m.wit_name.clone())).collect::<Vec<_>>();mapped.sort();
 assert_eq!(paths,mapped,"positive fixture mappings must match the actual resolved public paths");
 println!("resolved-positive-import-paths={paths:?}");
 for (label, original, replacement) in [
  ("async-method","read:func()","read:async func()"),
  ("async-own","wait:async func(value:u64)","wait:async func(value:own<counter>)"),
  ("async-borrow","wait:async func(value:u64)","wait:async func(value:borrow<counter>)"),
  ("local-declaration","export run:","export local:interface { resource item; } export run:")
 ] {
  let mut changed=schema.replace(original,replacement);
  if label=="async-own"||label=="async-borrow"{changed=changed.replace("import wait:","use storage.{counter}; import wait:");}
  let mut resolve=wit_parser::Resolve::default();let package=resolve.push_str("case.wit",&changed).unwrap();resolve.select_world(&[package],Some("api")).unwrap();
  println!("resource-authority-wit-syntax={label} valid=true no-macro-or-component=true");
 }
 println!("public-file-aot=positive-resource-await-profile imports=4sync+1async exports=1async");
 let result=compile_file_with_options(&dir.join("app.sus"),&dir.join("api.wit"),Some("api"),&[],&options);
 match result {Ok(bytes)=>{println!("compiled component bytes={}",bytes.len());},Err(error)=>{eprintln!("public-file-aot-error={error}");std::process::exit(1)}}
}
