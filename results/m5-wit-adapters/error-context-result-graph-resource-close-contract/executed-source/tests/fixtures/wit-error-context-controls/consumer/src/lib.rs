//! Pinned SDK-only control, original Suss test, MIT OR Apache-2.0.
use wit_bindgen::rt::async_support::ErrorContext;
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
struct Consumer;
impl Guest for Consumer {
    async fn exercise(scope: u32, mode: u32) -> u32 {
        assert!(mode < 5);
        assert_eq!(api::retained(), 0);
        let labels = [
            match scope % 3 {
                0 => String::new(),
                1 => format!("left:{scope}:λ🦀\0é"),
                _ => format!("雪\0{scope}"),
            },
            format!("right:{scope}:λ🦀\0雪"),
        ];
        if mode == 0 {
            api::keep(10, ErrorContext::new(&labels[0]));
            api::keep(20, ErrorContext::new(&labels[1]));
            assert_eq!(api::retained(), 2);
            assert_eq!(api::read(10), labels[0]);
            assert_eq!(api::read(20), labels[1]);
            let (first, second) = if scope % 2 == 0 { (10, 20) } else { (20, 10) };
            assert!(api::forget(first));
            assert!(!api::forget(first));
            assert_eq!(api::retained(), 1);
            assert_eq!(api::read(second), labels[usize::from(second == 20)]);
            assert!(api::forget(second));
        } else {
            for label in &labels {
                let context = match mode {
                    1 => api::make(label),
                    2 => api::make_async(label.clone()).await,
                    3 => api::relay(ErrorContext::new(label)),
                    4 => api::relay_async(ErrorContext::new(label)).await,
                    _ => unreachable!(),
                };
                assert_eq!(context.tag, 0xec01);
                assert_eq!(context.context.debug_message(), *label);
                drop(context);
            }
        }
        assert_eq!(api::retained(), 0);
        scope
    }
}
export!(Consumer);
