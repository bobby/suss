//! Original independent standalone async caller, MIT OR Apache-2.0.
wit_bindgen::generate!({path:"../api.wit",world:"rust-consumer"});
use test::standalone_owned::{api, storage::Counter};
struct Consumer;
fn physical(owner: &Counter) -> (u32, u64, u32) {
    (owner.identity(), owner.read(), owner.address())
}
impl Guest for Consumer {
    async fn exercise(scope: u32) -> (u32, u32) {
        let before = statistics();
        assert_eq!(before.2, 0);
        let wide = [u64::MAX, (1u64 << 63) + 11, 9_007_199_254_740_993, 0, 73][scope as usize % 5];
        let other = [
            u64::MAX - 19,
            (1u64 << 63) + 17,
            9_007_199_254_740_997,
            1,
            89,
            1024,
            57,
        ][scope as usize % 7];
        let owner = Counter::new(wide);
        let identity = physical(&owner);
        let owner = api::relay(owner).await;
        assert_eq!(physical(&owner), identity);
        assert!(api::stale());
        drop(owner);
        let shape = scope % 3;
        let fail = scope % 11 == 0;
        let caught = scope % 13 == 2;
        let mut expected = vec![];
        let packet = match shape {
            0 => Some(
                [wide, other]
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let owner = Counter::new(value);
                        let info = (
                            value.wrapping_add(17),
                            format!("standalone-rust-λ𝄞-{scope}-{index}"),
                        );
                        expected.push((physical(&owner), info.clone()));
                        api::Parcel { owner, info }
                    })
                    .collect::<Vec<_>>(),
            ),
            1 => Some(vec![]),
            _ => None,
        };
        let catches_before = api::caught_count();
        let reply = api::nested(packet, fail, caught).await;
        assert_eq!(
            api::caught_count(),
            catches_before + u32::from(caught && !fail)
        );
        if fail {
            assert!(matches!(reply,Err(ref message) if message=="typed-error-λ𝄞"));
        } else {
            let reply = reply.unwrap();
            assert_eq!(reply.is_some(), shape != 2);
            let parcels = reply.unwrap_or_default();
            assert_eq!(parcels.len(), expected.len());
            for (parcel, (identity, info)) in parcels.into_iter().zip(expected) {
                assert_eq!(physical(&parcel.owner), identity);
                assert_eq!(parcel.info, info);
                drop(parcel.owner);
            }
        }
        let after = statistics();
        assert_eq!(after.2, 0);
        let owners = if shape == 0 { 3 } else { 1 };
        assert_eq!((after.0 - before.0, after.1 - before.1), (owners, owners));
        (owners, owners)
    }
}
export!(Consumer);
