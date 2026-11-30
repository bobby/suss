//! Native test data/comparison helpers reused from this repository's
//! support/mixed_shapes.rs. Original MIT OR Apache-2.0 fixture code.
//! These construct independent expected native values; no boundary encoder.
use wasmtime::component::Val;
pub(super) fn assert_native(actual: &Val, expected: &Val) {
    match (actual, expected) {
        (Val::Float32(a), Val::Float32(e)) => {
            if e.is_nan() {
                assert!(a.is_nan());
            } else {
                assert_eq!(a.to_bits(), e.to_bits());
            }
        }
        (Val::Float64(a), Val::Float64(e)) => {
            if e.is_nan() {
                assert!(a.is_nan());
            } else {
                assert_eq!(a.to_bits(), e.to_bits());
            }
        }
        (Val::Record(a), Val::Record(e)) => {
            assert_eq!(a.len(), e.len());
            for ((ak, av), (ek, ev)) in a.iter().zip(e) {
                assert_eq!(ak, ek);
                assert_native(av, ev);
            }
        }
        (Val::Tuple(a), Val::Tuple(e))
        | (Val::List(a), Val::List(e))
        | (Val::FixedLengthList(a), Val::FixedLengthList(e)) => assert_native_list(a, e),
        (Val::Map(a), Val::Map(e)) => {
            let mut a = a.iter().collect::<Vec<_>>();
            let mut e = e.iter().collect::<Vec<_>>();
            a.sort_by_key(|(key, _)| format!("{key:?}"));
            e.sort_by_key(|(key, _)| format!("{key:?}"));
            assert_eq!(a.len(), e.len());
            for ((ak, av), (ek, ev)) in a.into_iter().zip(e) {
                assert_native(ak, ek);
                assert_native(av, ev);
            }
        }
        (Val::Variant(ak, a), Val::Variant(ek, e)) => {
            assert_eq!(ak, ek);
            assert_native_option(a, e);
        }
        (Val::Option(a), Val::Option(e)) => assert_native_option(a, e),
        (Val::Result(Ok(a)), Val::Result(Ok(e))) | (Val::Result(Err(a)), Val::Result(Err(e))) => {
            assert_native_option(a, e)
        }
        (Val::Flags(a), Val::Flags(e)) => {
            let mut a = a.clone();
            let mut e = e.clone();
            a.sort();
            e.sort();
            assert_eq!(a, e);
        }
        _ => assert_eq!(actual, expected),
    }
}
pub(super) fn assert_native_list(actual: &[Val], expected: &[Val]) {
    assert_eq!(actual.len(), expected.len());
    for (a, e) in actual.iter().zip(expected) {
        assert_native(a, e);
    }
}
fn assert_native_option(actual: &Option<Box<Val>>, expected: &Option<Box<Val>>) {
    match (actual, expected) {
        (Some(a), Some(e)) => assert_native(a, e),
        (None, None) => (),
        _ => panic!("native case changed: {actual:?} != {expected:?}"),
    }
}

pub(super) fn ordinary_packet(index: usize, text: &str) -> Val {
    let n = index % 3;
    let wide = [u64::MAX, 9_007_199_254_740_993, 0][n];
    Val::Record(vec![
        ("truth".into(), Val::Bool(n % 2 == 0)),
        ("tiny-s".into(), Val::S8([i8::MIN, i8::MAX, 0][n])),
        ("tiny-u".into(), Val::U8([0, u8::MAX, 1][n])),
        ("short-s".into(), Val::S16([i16::MIN, i16::MAX, 0][n])),
        ("short-u".into(), Val::U16([0, u16::MAX, 1][n])),
        ("int-s".into(), Val::S32([i32::MIN, i32::MAX, 0][n])),
        ("int-u".into(), Val::U32([0, u32::MAX, 1][n])),
        (
            "long-s".into(),
            Val::S64([i64::MIN, i64::MAX, 9_007_199_254_740_993][n]),
        ),
        ("long-u".into(), Val::U64(wide)),
        (
            "small".into(),
            Val::Float32([-0.0, f32::MAX, f32::NEG_INFINITY][n]),
        ),
        (
            "wide".into(),
            Val::Float64([f64::MAX, -0.0, f64::INFINITY][n]),
        ),
        ("scalar".into(), Val::Char(['\0', 'λ', '🦀'][n])),
        ("text".into(), Val::String(text.into())),
        (
            "rights".into(),
            Val::Flags(if n == 0 {
                vec![]
            } else {
                vec!["read".into(), "execute".into()]
            }),
        ),
        (
            "category".into(),
            Val::Enum(["first", "middle", "last"][n].into()),
        ),
        (
            "selected".into(),
            if index % 2 == 0 {
                Val::Variant("empty".into(), None)
            } else {
                Val::Variant(
                    "data".into(),
                    Some(Box::new(Val::Tuple(vec![
                        Val::String("λ\0🦀".into()),
                        Val::List(vec![Val::U8(0), Val::U8(255)]),
                    ]))),
                )
            },
        ),
        (
            "nested".into(),
            Val::List(vec![
                Val::Option(None),
                Val::Option(Some(Box::new(Val::Result(Ok(Some(Box::new(Val::Tuple(
                    vec![Val::U64(wide), Val::String("nested𝄞".into())],
                )))))))),
                Val::Option(Some(Box::new(Val::Result(Err(Some(Box::new(
                    Val::String("typed-error".into()),
                ))))))),
            ]),
        ),
        (
            "lookup".into(),
            Val::Map(vec![
                (
                    Val::String("λ🦀".into()),
                    Val::List(vec![
                        Val::Option(None),
                        Val::Option(Some(Box::new(Val::U64(wide)))),
                    ]),
                ),
                (Val::String("".into()), Val::List(vec![])),
            ]),
        ),
        (
            "fixed".into(),
            Val::FixedLengthList(vec![Val::U16(0), Val::U16(255), Val::U16(u16::MAX)]),
        ),
        (
            "maybe".into(),
            match index % 4 {
                0 => Val::Option(None),
                1 => Val::Option(Some(Box::new(Val::Option(None)))),
                _ => Val::Option(Some(Box::new(Val::Option(Some(Box::new(Val::Bool(
                    index % 4 == 3,
                ))))))),
            },
        ),
        (
            "empty".into(),
            if index % 2 == 0 {
                Val::Result(Ok(None))
            } else {
                Val::Result(Err(None))
            },
        ),
    ])
}
