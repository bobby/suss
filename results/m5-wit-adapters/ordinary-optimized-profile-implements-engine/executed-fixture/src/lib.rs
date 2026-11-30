//! Original independent ordinary standalone caller, MIT OR Apache-2.0.
wit_bindgen::generate!({path:"api.wit",world:"rust-consumer"});
use test::standalone_ordinary::api;
struct Consumer;
impl Guest for Consumer {
    async fn exercise(scope: u32) -> (u64, u32) {
        let wide = [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope as usize % 5];
        let mode = scope % 11 % 4;
        let delta = 17 + u64::from(scope % 7);
        let label = format!("generated:{}:λ\0🦀𝄞", scope % 13);
        let items = vec![None, Some(wide), Some(u64::from(scope % 17))];
        let packet = api::Packet {
            wide,
            label: label.clone(),
            items: items.clone(),
        };
        let outcome = if scope % 2 == 0 {
            api::run(scope + 1, packet, mode).await
        } else {
            api::run_alt(scope + 1, packet, mode).await
        };
        match mode {
            0 => {
                let result = outcome.expect("ordinary success");
                assert_eq!(result.wide, wide);
                assert_eq!(
                    result.label,
                    format!("{label}{}", if scope % 2 == 0 { "|run" } else { "|alt" })
                );
                let mut wanted = items;
                wanted.push(Some(delta));
                assert_eq!(result.items, wanted);
            }
            1 => {
                assert!(matches!(outcome,Err(ref message) if message==&format!("typed-{}",scope+1)))
            }
            _ => assert!(
                matches!(outcome,Err(ref message) if message==&format!("caught-{}",scope+1))
            ),
        }
        (wide, mode)
    }
}
export!(Consumer);
