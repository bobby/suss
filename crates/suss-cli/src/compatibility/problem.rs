//! Explain an analysis failure in terms of the library that contains it.
//! Classification only selects advice. It never enables a host branch.
use serde_json::{Value as Json, json};
use std::path::PathBuf;
use suss_compile::portable_analyze::Failure;
use suss_deps::Basis;
use suss_reader::forms::{Form, Kind, read_forms};

/// The innermost form that satisfies a test, searching selected branches too.
fn find<'a>(forms: &'a [Form], test: &dyn Fn(&Form) -> bool) -> Option<&'a Form> {
    forms.iter().find_map(|form| {
        let inner = match &form.kind {
            Kind::List(v) | Kind::Vector(v) | Kind::Map(v) | Kind::Set(v) => find(v, test),
            _ => None,
        };
        inner.or_else(|| test(form).then_some(form))
    })
}

fn after<'a>(message: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = &message[message.find(prefix)? + prefix.len()..];
    rest.split_whitespace().next()
}

/// A JVM or ClojureScript source file for a namespace that has no portable source.
fn other_source(namespace: &str, extension: &str, basis: &Basis) -> Option<PathBuf> {
    let relative = namespace.replace('.', "/").replace('-', "_") + extension;
    basis
        .paths()
        .iter()
        .map(|root| root.join(&relative))
        .find(|path| path.is_file())
}

fn java_name(name: &str) -> bool {
    // System/getenv, java.util.Date, Date. and java.util.Date/from
    let class = name.split_once('/').map_or(name, |(class, _)| class);
    let class = class.trim_end_matches('.');
    class
        .rsplit('.')
        .next()
        .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
}

pub fn describe(failure: &Failure, basis: &Basis) -> Json {
    let message = &failure.message;
    let text = failure
        .path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok());
    let forms = text
        .as_deref()
        .and_then(|text| read_forms(text).ok())
        .unwrap_or_default();
    let mut span = failure.span.clone();
    let within = |form: &Form| {
        failure
            .span
            .as_ref()
            .is_none_or(|span| span.start <= form.span.start && form.span.end <= span.end)
    };
    let name = after(message, "Unresolved Runtime name ")
        .or_else(|| after(message, "Unresolved Macro name "));
    let missing = after(message, "No source for namespace ");
    let mut source = None;
    let mut cljs_source = None;
    let (kind, advice) = if let Some(name) = name {
        // The analyzer reports the enclosing top-level form.
        // A constructor call names its class with a trailing dot.
        let named = |form: &Form| {
            within(form)
                && matches!(&form.kind, Kind::Symbol(s)
                    if s.to_string().trim_end_matches('.') == name)
        };
        if let Some(form) = find(&forms, &named) {
            span = Some(form.span.clone());
        }
        if name.starts_with("js/") {
            (
                "javascript-api",
                "Move this JavaScript call behind a :cljs branch and supply a :suss or :default implementation, such as a WIT import.",
            )
        } else if java_name(name) {
            (
                "java-interop",
                "Move this Java interop behind a :clj branch and supply a :suss or :default implementation.",
            )
        } else {
            (
                "unresolved-name",
                "Check the :require clause and supply a :suss or :default definition if only a host branch defines this name.",
            )
        }
    } else if let Some(namespace) = missing {
        source = other_source(namespace, ".clj", basis);
        if source.is_none() { cljs_source = other_source(namespace, ".cljs", basis); }
        if cljs_source.is_some() {
            (
                "cljs-only-namespace",
                "This namespace exists only as a ClojureScript .cljs file. Supply a .cljc or .sus source, or require it only in a :cljs branch.",
            )
        } else if source.is_none() {
            (
                "missing-namespace",
                "Add the library that provides this namespace, or require it only in a host branch.",
            )
        } else if message.contains("macro namespace") {
            (
                "jvm-only-macro",
                "This macro namespace exists only as a JVM .clj file. Supply it as .cljc or .sus so Suss can compile its macros.",
            )
        } else {
            (
                "jvm-only-namespace",
                "This namespace exists only as a JVM .clj file. Supply a .cljc or .sus source, or require it only in a :clj branch.",
            )
        }
    } else {
        let at = failure.span.as_ref().map(|span| span.start);
        let clause = find(&forms, &|form| {
            // Clause errors can cover the list or its leading keyword.
            within(form) && at.is_some_and(|at| form.span.start <= at + 1)
        });
        match clause.map(|form| &form.kind) {
            Some(Kind::String(_)) => (
                "npm-module",
                "Require this JavaScript module only in a :cljs branch and supply a :suss or :default implementation.",
            ),
            Some(Kind::Keyword(key)) if key.name == "import" => {
                ("java-import", "Move this Java import into a :clj branch.")
            }
            _ => (
                "unsupported-form",
                "Use :suss or :default implementations for host-specific code and supply portable compiled macros.",
            ),
        }
    };
    let origin = failure
        .path
        .as_ref()
        .and_then(|path| basis.origin(path).ok());
    let library = origin
        .as_ref()
        .and_then(|origin| origin.root.library.as_ref())
        .and_then(|name| basis.graph.libraries.get(name));
    let position = text.as_deref().zip(span.as_ref()).map(|(text, span)| {
        let prefix = &text[..span.start];
        let start = prefix.rfind('\n').map_or(0, |i| i + 1);
        json!({
            "bytes": [span.start, span.end],
            "line": 1 + prefix.matches('\n').count(),
            "column": 1 + prefix[start..].chars().count(),
            "form": &text[span.clone()],
        })
    });
    json!({
        "kind": kind,
        "message": message,
        "origin": origin,
        "revision": library.and_then(|library| library.revision.as_ref()),
        "source": position,
        "jvmSource": source,
        "cljsSource": cljs_source,
        "advice": advice,
    })
}
