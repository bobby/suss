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
        _ => None,
    }
}
