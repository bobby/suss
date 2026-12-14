// Copyright (c) Rich Hickey. All rights reserved.
// The use and distribution terms for this software are covered by the
// Eclipse Public License 1.0 (http://opensource.org/licenses/eclipse-1.0.php).
// By using this software in any fashion, you agree to be bound by its terms.
// You must not remove this notice, or any other, from this software.
// SPDX-License-Identifier: EPL-1.0
// Adapted from pinned cljs/core.cljc build-positional-factory (1760–1769)
// and build-map-factory (1960–1970). Complete originals and hashes remain in
// docs/compatibility/record-macro-foundations/provenance.json.
// These functions execute as compiled Suss in the Macro Store. They generate
// ordinary source definitions; no Rust form evaluator constructs the factories.
pub(crate) const SOURCE: &str = include_str!("../../../../../../docs/compatibility/record-macro-foundations/factories.sus");
