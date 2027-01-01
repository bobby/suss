//! Original Suss library sources selected independently for each execution phase.
use super::resolve::Phase;

pub(crate) fn binding_library(namespace: &str, phase: Phase) -> bool {
    phase == Phase::Runtime && matches!(namespace, "suss.wit" | "suss.result")
}

/// Public libraries with a macro companion imported by the ordinary libspec.
pub(super) fn paired(namespace: &str) -> bool {
    matches!(namespace, "suss.async" | "suss.core.async") || paired_exports(namespace).is_some()
}
/// The functions that a paired library's refer-all includes. One without a list
/// marks its helpers as private. Keep the runtime refer-all surface explicit so private helpers never leak.
pub(super) fn paired_exports(namespace: &str) -> Option<&'static [&'static str]> {
    match namespace {
        "clojure.template" => Some(&["apply-template"]),
        "clojure.pprint" => Some(&[
            "*print-pprint-dispatch*", "*print-pretty*", "*print-right-margin*", "pprint",
            "print-table", "set-pprint-dispatch", "simple-dispatch", "write", "write-out",
        ]),
        "clojure.repl" => Some(&["apropos", "dir-fn", "find-doc", "pst", "root-cause"]),
        "clojure.spec.alpha" => Some(&[
            "*coll-check-limit*", "*coll-error-limit*", "*compile-asserts*", "*explain-out*",
            "*fspec-iterations*", "*recursion-limit*", "Spec", "Specize", "abbrev",
            "alt-impl", "amp-impl", "and-spec-impl", "assert*", "cat-impl", "check-asserts",
            "check-asserts?", "conform", "conform*", "def-impl", "describe", "describe*",
            "every-impl", "exercise", "exercise-fn", "explain", "explain*", "explain-data",
            "explain-data*", "explain-out", "explain-printer", "explain-str", "form", "fspec-impl",
            "gen", "gen*", "get-spec", "inst-in-range?", "int-in-range?", "invalid?",
            "map-spec-impl", "maybe-impl", "merge-spec-impl", "multi-spec-impl", "nilable-impl",
            "nonconforming", "or-spec-impl", "regex-spec-impl", "regex?", "registry", "rep+impl",
            "rep-impl", "spec-impl", "spec?", "specize*", "tuple-impl", "unform", "unform*",
            "valid?", "with-gen", "with-gen*",
        ]),
        "clojure.test" => Some(&[
            "*initial-report-counters*", "*report-counters*", "*test-out*", "*testing-contexts*",
            "*testing-vars*", "compose-fixtures", "do-report", "inc-report-counter",
            "join-fixtures", "report", "run-all-tests", "run-test-var", "run-tests",
            "successful?", "test-all-vars", "test-ns", "test-var", "test-vars",
            "testing-contexts-str", "testing-vars-str", "use-fixtures",
        ]),
        _ => None,
    }
}

/// Libraries whose functions macros don't have at first. Most programs use only
/// their macros, and compiling the functions for macros too takes time.
pub(crate) const FUNCTIONS_ON_DEMAND: &[&str] = &["clojure.spec.alpha", "clojure.test"];

/// Whether a reload leaves a library as it is. What programs made with this
/// one, such as the specs in its registry, needs the protocols it has now.
pub(crate) fn survives_reload(namespace: &str) -> bool { namespace == "clojure.spec.alpha" }

/// Bundled libraries meant to be required, for searches across them.
pub const LIBRARIES: &[&str] = &[
    "clojure.core.reducers", "clojure.core.specs.alpha", "clojure.data", "clojure.edn", "clojure.math",
    "clojure.pprint", "clojure.repl", "clojure.set", "clojure.spec.alpha",
    "clojure.spec.gen.alpha", "clojure.string", "clojure.template",
    "clojure.test", "clojure.walk", "clojure.zip", "suss.async", "suss.core.async",
    "suss.edn", "suss.io.utf8", "suss.io.wasi", "suss.result", "suss.wit",
];

/// Sources that ship with Suss for a namespace: the display path and text of
/// its functions, then of its macros if those are separate.
pub fn bundled(namespace: &str) -> Vec<(&'static str, &'static str)> {
    let namespace = super::resolve::canonical(namespace);
    if namespace == "suss.core" {
        return vec![("<suss-stdlib>/suss/core.sus", super::bootstrap::SOURCE)];
    }
    let environment = super::resolve::Environment::default();
    let mut found: Vec<_> = [Phase::Runtime, Phase::Macro]
        .into_iter()
        .filter_map(|phase| source(namespace, phase, &environment))
        .collect();
    found.dedup();
    found
}

pub(super) fn source(
    namespace: &str,
    phase: Phase,
    environment: &super::resolve::Environment,
) -> Option<(&'static str, &'static str)> {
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
        ("suss.edn", Phase::Runtime | Phase::Macro) => {
            Some(("<suss-stdlib>/suss/edn.sus", include_str!("stdlib/edn.sus")))
        }
        ("clojure.core.reducers", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/core/reducers.sus",
            include_str!("stdlib/clojure-reducers.sus"),
        )),
        ("suss.template", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/suss/template.sus",
            include_str!("stdlib/template.sus"),
        )),
        ("clojure.template", Phase::Runtime) => Some((
            "<suss-stdlib>/clojure/template.sus",
            include_str!("stdlib/clojure-template.sus"),
        )),
        ("clojure.template", Phase::Macro) => Some((
            "<suss-stdlib>/clojure/template-macros.sus",
            concat!(
                include_str!("stdlib/clojure-template.sus"),
                include_str!("stdlib/clojure-template-macros.sus")
            ),
        )),
        ("clojure.pprint", Phase::Runtime) => Some((
            "<suss-stdlib>/clojure/pprint.sus",
            include_str!("stdlib/clojure-pprint.sus"),
        )),
        ("clojure.pprint", Phase::Macro) => Some((
            "<suss-stdlib>/clojure/pprint-macros.sus",
            concat!(include_str!("stdlib/clojure-pprint.sus"), include_str!("stdlib/clojure-pprint-macros.sus")),
        )),
        ("clojure.repl", Phase::Runtime) => Some((
            "<suss-stdlib>/clojure/repl.sus",
            include_str!("stdlib/clojure-repl.sus"),
        )),
        ("clojure.repl", Phase::Macro) => Some((
            "<suss-stdlib>/clojure/repl-macros.sus",
            include_str!("stdlib/clojure-repl-macros.sus"),
        )),
        ("suss.io.utf8", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/suss/io/utf8.sus",
            include_str!("stdlib/io-utf8.sus"),
        )),
        ("suss.io.wasi", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/io/wasi.sus",
            include_str!("stdlib/io-wasi.sus"),
        )),
        ("clojure.spec.alpha", Phase::Runtime) => Some((
            "<suss-stdlib>/clojure/spec/alpha.sus",
            include_str!("stdlib/clojure-spec.sus"),
        )),
        ("clojure.spec.alpha", Phase::Macro) => Some((
            "<suss-stdlib>/clojure/spec/alpha-macros.sus",
            include_str!("stdlib/clojure-spec-macros.sus"),
        )),
        ("clojure.core.specs.alpha", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/core/specs/alpha.sus",
            include_str!("stdlib/clojure-core-specs.sus"),
        )),
        ("clojure.spec.gen.alpha", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/spec/gen/alpha.sus",
            include_str!("stdlib/clojure-spec-gen.sus"),
        )),
        ("clojure.test", Phase::Runtime) => Some((
            "<suss-stdlib>/clojure/test.sus",
            include_str!("stdlib/clojure-test.sus"),
        )),
        ("clojure.test", Phase::Macro) => Some((
            "<suss-stdlib>/clojure/test-macros.sus",
            include_str!("stdlib/clojure-test-macros.sus"),
        )),
        ("clojure.walk", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/walk.sus",
            include_str!("stdlib/clojure-walk.sus"),
        )),
        ("clojure.zip", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/zip.sus",
            include_str!("stdlib/clojure-zip.sus"),
        )),
        ("clojure.data", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/data.sus",
            include_str!("stdlib/clojure-data.sus"),
        )),
        ("clojure.math", Phase::Runtime | Phase::Macro) => Some((
            "<suss-stdlib>/clojure/math.sus",
            include_str!("stdlib/clojure-math.sus"),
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
        // Only the selected world can supply canonical operations. These
        // bindings never manufacture a component import in a pure program.
        ("suss.core.async.impl.wit-stream", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async/impl/wit-stream.sus",
            if environment.has_import("suss.wit.stream", "read")
                && environment.has_import("suss.resource", "close!")
            {
                include_str!("stdlib/core-async-wit-stream.sus")
            } else {
                "(ns suss.core.async.impl.wit-stream) (def read-items nil) (def dispose nil)"
            },
        )),
        ("suss.core.async.impl.wit-future", Phase::Runtime) => Some((
            "<suss-stdlib>/suss/core/async/impl/wit-future.sus",
            if environment.has_import("suss.wit.future", "read")
                && environment.has_import("suss.resource", "close!")
            {
                include_str!("stdlib/core-async-wit-future.sus")
            } else {
                "(ns suss.core.async.impl.wit-future) (def read-value nil) (def dispose nil)"
            },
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
