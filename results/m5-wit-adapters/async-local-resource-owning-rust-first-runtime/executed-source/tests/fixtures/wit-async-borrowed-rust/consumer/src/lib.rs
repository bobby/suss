//! Independent generated Rust borrowed-method caller, MIT OR Apache-2.0.
use std::{future::{Future,poll_fn},pin::pin,task::Poll};
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::async_borrowed::storage::statistics;
struct Consumer;
fn values(scope:u32)->[u64;4] {
 [ [u64::MAX,1<<63,9007199254740993,0,29][scope as usize%5],
   [u64::MAX-17,(1<<63)+11,9007199254740995,1,88,1024,57][scope as usize%7],
   [(1<<63)+37,41,u64::MAX-1][scope as usize%3],
   [9007199254740997,u64::MAX-7,0,1<<63][scope as usize%4] ]
}
fn dispose(reply:Result<Counter,String>,value:u64,label:String,fail:bool,source_error:bool,ticket:u32) {
 if fail {assert_eq!(reply.err().unwrap(),label);return;}
 if source_error {assert_eq!(reply.err().unwrap(),format!("caught-source-{ticket}"));return;}
 let owner=reply.unwrap();assert_eq!(owner.read(),value);assert!(owner.identity()>0);drop(owner);
}
impl Guest for Consumer {
 async fn exercise(scope:u32)->(u32,u32) {
  let initial=statistics();assert_eq!(initial.live,0);
  let v=values(scope);let fail=[scope%11==0,scope%13==0];
  let thrown=[scope%3==1,scope%7==2];
  let labels=[format!("rust-λ𝄞-\0-{scope}-10"),format!("rust-λ𝄞-\0-{scope}-20")];
  let mut a=pin!(run(v[0],v[1],10,labels[0].clone(),fail[0],thrown[0]));
  let mut b=pin!(run(v[2],v[3],20,labels[1].clone(),fail[1],thrown[1]));
  poll_fn(|cx| {
   assert!(a.as_mut().poll(cx).is_pending());assert!(b.as_mut().poll(cx).is_pending());
   let now=statistics();assert_eq!(now.live,4);
   if now.started==initial.started+2 && gate() {Poll::Ready(())}
   else {cx.waker().wake_by_ref();Poll::Pending}
  }).await;
  if scope%2==0 {
   dispose(a.await,v[1],labels[0].clone(),fail[0],thrown[0],10);
   let middle=statistics();assert_eq!(middle.live,2);assert_eq!(middle.returned,initial.returned+1);
   assert!(gate());dispose(b.await,v[3],labels[1].clone(),fail[1],thrown[1],20);
  } else {
   dispose(b.await,v[3],labels[1].clone(),fail[1],thrown[1],20);
   let middle=statistics();assert_eq!(middle.live,2);assert_eq!(middle.returned,initial.returned+1);
   assert!(gate());dispose(a.await,v[1],labels[0].clone(),fail[0],thrown[0],10);
  }
  let end=statistics();assert_eq!(end.live,0);assert_eq!(end.opened-initial.opened,4);
  assert_eq!(end.dropped-initial.dropped,4);assert_eq!(end.started-initial.started,2);
  assert_eq!(end.returned-initial.returned,2);(4,2)
 }
}
export!(Consumer);
