// Copyright (c) Rich Hickey. All rights reserved.
// SPDX-License-Identifier: EPL-1.0
// Complete pinned upstream sources/notices remain in
// docs/compatibility/record-macro-foundations. These helpers execute compiled
// Suss; no Rust form evaluator builds record expansions.
pub(crate) const SOURCE: &str = include_str!("../../../../../../docs/compatibility/record-macro-foundations/public.sus");

pub(crate) const MACRO_SOURCE: &str = include_str!("../../../../../../docs/compatibility/record-macro-foundations/public-macro.sus");
