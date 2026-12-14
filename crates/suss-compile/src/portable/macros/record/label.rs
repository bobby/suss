// Copyright (c) Rich Hickey. All rights reserved.
// SPDX-License-Identifier: EPL-1.0
// Complete scalar-name munging branch and source tables retained under
// docs/compatibility/record-analyzer-context. The record emitter passes a
// resolved type-name symbol; analyzer-map munging is a separate interface.
// Executes compiled Suss with UTF-16 storage, not a host form evaluator.
pub(crate) const SOURCE: &str = include_str!("../../../../../../docs/compatibility/record-macro-foundations/label.sus");
