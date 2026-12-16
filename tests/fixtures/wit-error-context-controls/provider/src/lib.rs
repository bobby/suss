//! Pinned SDK-only control, original Suss test, MIT OR Apache-2.0.
use std::{cell::RefCell, collections::BTreeMap};
use wit_bindgen::rt::async_support::ErrorContext;
wit_bindgen::generate!({path:"../api.wit",world:"rust-provider"});
thread_local! {static RETAINED:RefCell<BTreeMap<u32,ErrorContext>>=RefCell::new(BTreeMap::new());}
use exports::api::Envelope;
struct Provider;
impl exports::api::Guest for Provider {
    fn make(text: String) -> Envelope {
        Envelope {
            tag: 0xec01,
            context: ErrorContext::new(&text),
        }
    }
    async fn make_async(text: String) -> Envelope {
        Envelope {
            tag: 0xec01,
            context: ErrorContext::new(&text),
        }
    }
    fn relay(value: ErrorContext) -> Envelope {
        Envelope {
            tag: 0xec01,
            context: value,
        }
    }
    async fn relay_async(value: ErrorContext) -> Envelope {
        Envelope {
            tag: 0xec01,
            context: value,
        }
    }
    fn keep(ticket: u32, value: ErrorContext) {
        RETAINED.with(|table| {
            assert!(table.borrow_mut().insert(ticket, value).is_none());
        });
    }
    fn read(ticket: u32) -> String {
        RETAINED.with(|table| {
            table
                .borrow()
                .get(&ticket)
                .expect("missing retained context")
                .debug_message()
        })
    }
    fn forget(ticket: u32) -> bool {
        RETAINED.with(|table| table.borrow_mut().remove(&ticket).is_some())
    }
    fn retained() -> u32 {
        RETAINED.with(|table| table.borrow().len() as u32)
    }
}
export!(Provider);
