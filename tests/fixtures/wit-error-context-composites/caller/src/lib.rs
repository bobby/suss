//! Original Suss pinned SDK composite caller, MIT OR Apache-2.0.
use wit_bindgen::rt::async_support::ErrorContext;
wit_bindgen::generate!({path:"../api.wit",world:"rust-caller"});
struct Caller;
impl Guest for Caller {
 async fn exercise(scope:u32, asynchronous:bool)->u32 {
  assert_eq!(api::live(),0);
  let selected=scope>>24;assert!(selected<=7);
  let label=match scope%3 {0=>String::new(),1=>format!("scope:{scope}:λ🦀\0é"),_=>format!("雪\0{scope}")};
  let wide=u64::MAX-u64::from(scope);
  let signed=i64::MIN+i64::from(scope);
  if selected==0||selected==1 {let ticket=scope.wrapping_mul(16).wrapping_add(0);
   let value=ErrorContext::new(&label);
   let output=if asynchronous {api::echo_direct_async(ticket,value).await}else{api::echo_direct(ticket,value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!(output.payload.debug_message(),label);
  }
  if selected==0||selected==2 {let ticket=scope.wrapping_mul(16).wrapping_add(1);
   let value=ErrorContext::new(&label);
   let output=if asynchronous {api::echo_alias_async(ticket,value).await}else{api::echo_alias(ticket,value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!(output.payload.debug_message(),label);
  }
  if selected==0||selected==3 {let ticket=scope.wrapping_mul(16).wrapping_add(2);
   let value=api::Packet {wide,signed,context:ErrorContext::new(&label),repeated:Some(ErrorContext::new(&label)),label:label.clone()};
   let output=if asynchronous {api::echo_record_async(ticket,value).await}else{api::echo_record(ticket,&value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!((output.payload.wide,output.payload.signed),(wide,signed));assert_eq!(output.payload.label,label);assert_eq!(output.payload.context.debug_message(),label);assert_eq!(output.payload.repeated.unwrap().debug_message(),label);
  }
  if selected==0||selected==4 {let ticket=scope.wrapping_mul(16).wrapping_add(3);
   let value=(wide,ErrorContext::new(&label),label.clone(),Some(ErrorContext::new(&label)));
   let output=if asynchronous {api::echo_tuple_async(ticket,value).await}else{api::echo_tuple(ticket,&value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!(output.payload.0,wide);assert_eq!(output.payload.2,label);assert_eq!(output.payload.1.debug_message(),label);assert_eq!(output.payload.3.unwrap().debug_message(),label);
  }
  if selected==0||selected==5 {let ticket=scope.wrapping_mul(16).wrapping_add(4);
   let value=vec![Some(ErrorContext::new(&label)),None,Some(ErrorContext::new(&label))];
   let output=if asynchronous {api::echo_list_async(ticket,value).await}else{api::echo_list(ticket,&value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!(output.payload.len(),3);assert!(output.payload[1].is_none());for item in output.payload.into_iter().flatten(){assert_eq!(item.debug_message(),label);}
  }
  if selected==0||selected==6 {let ticket=scope.wrapping_mul(16).wrapping_add(5);
   let value=if scope%2==0 {Some(ErrorContext::new(&label))}else{None};
   let output=if asynchronous {api::echo_option_async(ticket,value).await}else{api::echo_option(ticket,value)};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   assert_eq!(output.payload.is_some(),scope%2==0);if let Some(context)=output.payload {assert_eq!(context.debug_message(),label);}
  }
  if selected==0||selected==7 {let ticket=scope.wrapping_mul(16).wrapping_add(6);
   let value=if scope%2==0 {Ok(ErrorContext::new(&label))}else{Err(label.clone())};
   let output=if asynchronous {api::echo_result_async(ticket,value).await}else{api::echo_result(ticket,value.map_err(|_|label.as_str()))};
   assert_eq!(output.scope,ticket);assert_eq!(api::live(),1);assert!(api::close(ticket));assert!(!api::close(ticket));assert_eq!(api::live(),0);
   match output.payload {Ok(context)=>{assert_eq!(scope%2,0);assert_eq!(context.debug_message(),label);},Err(text)=>{assert_eq!(scope%2,1);assert_eq!(text,label);}}
  }
  assert_eq!(api::live(),0);scope
 }
}
export!(Caller);
