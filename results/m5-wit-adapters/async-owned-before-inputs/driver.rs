use std::path::Path;
use suss_compile::portable_aot::{AotOptions,AsyncImportMapping,compile_file_with_options};
use suss_reader::Symbol;
fn main(){
 let args=std::env::args().collect::<Vec<_>>();let expected=&args[1];let dir=Path::new(&args[2]);
 let actual=suss_compile::compiler_source_sha256();println!("compiled-library-source-sha256={actual}");assert_eq!(actual,expected.as_str(),"must use the exact implementation being inspected");
 const PROVIDER:&str="test:async-owned/storage@1.0.0";
 let options=AotOptions{exports:["run","run-alt"].into_iter().map(|n|(n.into(),Symbol::namespaced("app",n))).collect(),imports:[("[constructor]counter","open"),("[method]counter.read","read"),("[method]counter.identity","identity")].into_iter().map(|(p,n)|(format!("{PROVIDER}#{p}"),Symbol::namespaced("host",n))).collect(),async_imports:["relay","consume"].into_iter().map(|n|AsyncImportMapping{wit_name:format!("{PROVIDER}#{n}"),source:Symbol::namespaced("host",n)}).collect(),..Default::default()};
 let schema=std::fs::read_to_string(dir.join("api.wit")).unwrap();let mut resolve=wit_parser::Resolve::default();let package=resolve.push_str("api.wit",&schema).unwrap();let world=resolve.select_world(&[package],Some("api")).unwrap();let mut paths=vec![];
 for(k,item)in &resolve.worlds[world].imports{if let wit_parser::WorldItem::Interface{id,..}=item{for name in resolve.interfaces[*id].functions.keys(){paths.push(format!("{}#{name}",resolve.name_world_key(k)));}}}paths.sort();let mut mapped=options.imports.iter().map(|(p,_)|p.clone()).chain(options.async_imports.iter().map(|m|m.wit_name.clone())).collect::<Vec<_>>();mapped.sort();assert_eq!(paths,mapped);println!("resolved-selected-import-paths={paths:?}");
 println!("public-file-aot=async-owned-parameters-and-results;3sync+2asyncimports;2ordinaryasyncexports");
 match compile_file_with_options(&dir.join("app.sus"),&dir.join("api.wit"),Some("api"),&[],&options){Ok(bytes)=>{eprintln!("unexpected-before-support bytes={}; stopping before validation/engine/native execution",bytes.len());std::process::exit(2)},Err(error)=>{eprintln!("public-file-aot-error={error}");std::process::exit(1)}}
}
