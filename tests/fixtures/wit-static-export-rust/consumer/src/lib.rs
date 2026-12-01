//! Original independent generated-Rust static-member consumer, MIT OR Apache-2.0.
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::async_resource_statics::factory::Marker;
struct Consumer;
impl Guest for Consumer {
    async fn exercise(scope: u32) -> u64 {
        let expected =
            [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope as usize % 5];
        let owner = Marker::make(expected, 10).await;
        let owner = Marker::relay(owner, 20).await;
        if scope % 3 == 0 {
            drop(owner);
            expected
        } else {
            let actual = Marker::consume(owner, 30).await;
            assert_eq!(actual, expected);
            actual
        }
    }
}
export!(Consumer);
