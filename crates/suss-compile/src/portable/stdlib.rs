//! Original Suss library sources selected independently for each execution phase.
use super::resolve::Phase;

pub(crate) fn binding_library(namespace: &str, phase: Phase) -> bool {
    phase == Phase::Runtime && matches!(namespace, "suss.wit" | "suss.result")
}

pub(super) fn source(namespace: &str, phase: Phase) -> Option<(&'static str, &'static str)> {
    match (namespace, phase) {
        ("suss.result", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/result.sus",
            include_str!("aot/driver/result.sus"),
        )),
        ("suss.wit", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/wit.sus",
            include_str!("aot/driver/wit.sus"),
        )),
        ("suss.async", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/async.sus",
            include_str!("stdlib/async.sus"),
        )),
        ("suss.async", Phase::Macro) => Some((
            "<suss-stdlib>/suss/async-macros.sus",
            include_str!("stdlib/async-macros.sus"),
        )),
        ("suss.edn", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/suss/edn.sus",
            include_str!("stdlib/edn.sus"),
        )),
        ("clojure.set", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/set.sus",
            include_str!("stdlib/clojure-set.sus"),
        )),
        ("clojure.string", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/string.sus",
            include_str!("stdlib/clojure-string.sus"),
        )),
        ("clojure.edn", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/edn.sus",
            include_str!("stdlib/clojure-edn.sus"),
        )),
        ("suss.core.async.impl.protocols", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async/impl/protocols.sus",
            include_str!("stdlib/core-async-protocols.sus"),
        )),
        ("suss.core.async.impl.buffers", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async/impl/buffers.sus",
            include_str!("stdlib/core-async-buffers.sus"),
        )),
        ("suss.core.async.impl.channels", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async/impl/channels.sus",
            include_str!("stdlib/core-async-channels.sus"),
        )),
        ("suss.core.async", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async.sus",
            include_str!("stdlib/core-async.sus"),
        )),
        ("suss.core.async", Phase::Macro) => Some((
            "<suss-stdlib>/suss/core/async-macros.sus",
            include_str!("stdlib/core-async-macros.sus"),
        )),
        _ => None,
    }
}
