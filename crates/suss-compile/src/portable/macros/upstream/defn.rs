// Copyright (c) Rich Hickey. All rights reserved.
// The use and distribution terms for this software are covered by the
// Eclipse Public License 1.0 (http://opensource.org/licenses/eclipse-1.0.php).
// By using this software in any fashion, you agree to be bound by its terms.
// You must not remove this notice, or any other, from this software.
// SPDX-License-Identifier: EPL-1.0
// Adapted from pinned cljs/core.cljc defn, lines 3364–3434.
// See docs/compatibility/compiled-defn-provenance.json and runtime/core-import/epl-v10.html.
// Native fn arity dispatch replaces JavaScript function properties. Expansion
// executes in the compiled Macro Store; this is not a Rust macro evaluator.
// Return tags follow Clojure 1.12.6 core.clj's defn: :rettag belongs on the
// fn form, not on arbitrary initializers of a var tagged by def.
pub(crate) const SOURCE: &str = include_str!("../../../../../../docs/compatibility/bootstrap/defn.sus");
