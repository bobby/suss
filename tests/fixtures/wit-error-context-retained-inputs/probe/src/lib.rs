//! SDK input-lowering isolation, original Suss fixture, MIT OR Apache-2.0.
use wit_bindgen::rt::async_support::ErrorContext;
wit_bindgen::generate!({path:"../probe.wit",world:"probe"});
struct Probe;
impl Guest for Probe {
 fn run(mode:u32)->u32 {
  match mode {
   0=>take_direct(ErrorContext::new("direct")),
   1=>take_option(Some(ErrorContext::new("some"))),
   2=>take_result(Ok(ErrorContext::new("ok"))),
   3=>take_option(None),
   4=>take_result(Err("error branch")),
   _=>panic!("unknown input probe mode"),
  }
  mode
 }
}
export!(Probe);
