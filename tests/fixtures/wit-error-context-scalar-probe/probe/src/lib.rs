//! Minimal pinned SDK scalar-export probe, original Suss, MIT OR Apache-2.0.
use wit_bindgen::rt::async_support::ErrorContext;
wit_bindgen::generate!({path:"../api.wit",world:"probe"});
struct Probe;
impl Guest for Probe {
    fn make() -> ErrorContext {
        ErrorContext::new("scalar-probe")
    }
}
export!(Probe);
