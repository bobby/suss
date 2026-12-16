//! Original long and double representation helpers (ADR-0003, #335).
//!
//! A long is an i31 when it fits in 31 signed bits and a boxed `LONG` struct
//! otherwise, so each long has exactly one representation. A double is a
//! boxed `NUMBER` struct. Every i31 that reaches a value is a long: nil is
//! `ref.null` and the other sentinels are structs.
use super::*;

mod arithmetic;
mod fast_paths;
mod hash;
mod representation;
mod text;

pub(super) use arithmetic::{arithmetic, boxed_subtractions, functions};
pub(super) use fast_paths::{
    long_arithmetic_fast_path, long_relation_fast_path, relation, small_arithmetic_fast_path,
    small_call_fast_path, small_relation_fast_path,
};
pub(crate) use hash::hash_long_in;
pub(super) use hash::{hash, hash_unencoded_chars, string_hash};
pub(super) use representation::{both_integers, both_longs, fits_i31, intrinsics, number_test};
pub(super) use text::{append, parse, string};
pub use representation::{long_box_in, long_test, long_to_i64, number_to_f64};
