//! Split suite library aliases and referrals across Runtime and Macro.
use super::{BTreeMap, HARNESS, read_forms, resolve_conditionals};
use suss_reader::forms::{Form, Kind};

const TEST_MACROS: &str = "suss.harness.test-macros";
const PORTABILITY: &str = "clojure.core-test.portability";
const PORTABILITY_MACROS: &str = "suss.harness.portability-macros";
// Names the suite refers that are macros upstream: cljs.test's assertion and
// definition macros (async included, though the harness lacks it) and the
// portability helper's when-var-exists. Other referred names are functions.
const TEST_MACRO_NAMES: &[&str] = &["deftest", "is", "are", "testing", "use-fixtures", "async"];
const PORTABILITY_MACRO_NAMES: &[&str] = &["when-var-exists"];

/// Print the forms a namespace declaration may contain; None for anything else.
fn print(form: &Form) -> Option<String> {
    if !form.metadata.is_empty() {
        return None;
    }
    let join = |items: &[Form]| -> Option<String> {
        Some(
            items
                .iter()
                .map(print)
                .collect::<Option<Vec<_>>>()?
                .join(" "),
        )
    };
    Some(match &form.kind {
        Kind::Nil => "nil".into(),
        Kind::Bool(value) => value.to_string(),
        Kind::Symbol(symbol) => symbol.to_string(),
        Kind::Keyword(keyword) => match &keyword.namespace {
            Some(namespace) => format!(":{namespace}/{}", keyword.name),
            None => format!(":{}", keyword.name),
        },
        Kind::String(units) => serde_json::to_string(&String::from_utf16(units).ok()?).ok()?,
        Kind::List(items) => format!("({})", join(items)?),
        Kind::Vector(items) => format!("[{}]", join(items)?),
        Kind::Map(items) => format!("{{{}}}", join(items)?),
        _ => return None,
    })
}

fn symbol_name(form: &Form) -> Option<String> {
    match &form.kind {
        Kind::Symbol(symbol) => Some(symbol.to_string()),
        _ => None,
    }
}

/// Route the suite's `clojure.test` and portability requires to the harness.
///
/// cljs.test and the upstream portability namespace define macros beside
/// runtime functions and are referred with `:refer-macros` or `:refer`. A Suss
/// runtime namespace cannot yet define macros, so each such libspec becomes a
/// runtime require plus an explicit `:require-macros` of the harness macros.
/// Other libspecs and clauses are unchanged. Returns None when the source
/// cannot be read, which the namespace load then reports exactly.
pub(super) fn route_namespace(source: &str) -> Option<String> {
    let forms = resolve_conditionals(read_forms(source).ok()?).ok()?;
    let declaration = forms.first()?;
    let Kind::List(items) = &declaration.kind else {
        return None;
    };
    if symbol_name(items.first()?).as_deref() != Some("ns") {
        return None;
    }
    let mut parts = vec!["ns".to_string(), print(items.get(1)?)?];
    #[derive(Default)]
    struct MacroSpec {
        alias: Option<String>,
        refers: Vec<String>,
    }
    let mut macros: BTreeMap<&str, MacroSpec> = BTreeMap::new();
    for clause in &items[2..] {
        let Kind::List(clause_items) = &clause.kind else {
            parts.push(print(clause)?);
            continue;
        };
        let is_require = matches!(clause_items.first().map(|f| &f.kind),
            Some(Kind::Keyword(k)) if k.namespace.is_none() && k.name == "require");
        if !is_require {
            parts.push(print(clause)?);
            continue;
        }
        let mut specs = vec![":require".to_string()];
        for spec in &clause_items[1..] {
            let Kind::Vector(libspec) = &spec.kind else {
                specs.push(print(spec)?);
                continue;
            };
            let library = libspec.first().and_then(symbol_name);
            let (runtime, macro_namespace, macro_names) = match library.as_deref() {
                Some("clojure.test" | "cljs.test") => (HARNESS, TEST_MACROS, TEST_MACRO_NAMES),
                Some(PORTABILITY) => (PORTABILITY, PORTABILITY_MACROS, PORTABILITY_MACRO_NAMES),
                _ => {
                    specs.push(print(spec)?);
                    continue;
                }
            };
            let mut runtime_spec = vec![runtime.to_string()];
            let mut runtime_refers = Vec::new();
            for option in libspec[1..].chunks(2) {
                let [key, value] = option else { return None };
                let Kind::Keyword(key) = &key.kind else {
                    return None;
                };
                match key.name.as_str() {
                    "as" => {
                        let alias = print(value)?;
                        runtime_spec.extend([":as".into(), alias.clone()]);
                        macros.entry(macro_namespace).or_default().alias = Some(alias);
                    }
                    "refer" | "refer-macros" => {
                        let Kind::Vector(names) = &value.kind else {
                            return None;
                        };
                        for name in names {
                            let printed = print(name)?;
                            if macro_names.contains(&printed.as_str()) {
                                macros
                                    .entry(macro_namespace)
                                    .or_default()
                                    .refers
                                    .push(printed);
                            } else {
                                runtime_refers.push(printed);
                            }
                        }
                    }
                    "include-macros" => {}
                    _ => return None,
                }
            }
            if !runtime_refers.is_empty() {
                runtime_spec.push(format!(":refer [{}]", runtime_refers.join(" ")));
            }
            specs.push(format!("[{}]", runtime_spec.join(" ")));
        }
        parts.push(format!("({})", specs.join(" ")));
    }
    if !macros.is_empty() {
        let specs = macros
            .iter()
            .map(|(namespace, spec)| {
                let mut parts = vec![namespace.to_string()];
                if let Some(alias) = &spec.alias {
                    parts.push(format!(":as {alias}"));
                }
                if !spec.refers.is_empty() {
                    parts.push(format!(":refer [{}]", spec.refers.join(" ")));
                }
                format!("[{}]", parts.join(" "))
            })
            .collect::<Vec<_>>();
        parts.push(format!("(:require-macros {})", specs.join(" ")));
    }
    let routed = format!("({})", parts.join(" "));
    Some(format!(
        "{}{routed}{}",
        &source[..declaration.span.start],
        &source[declaration.span.end..]
    ))
}

#[test]
fn clojure_test_suite_routes_suite_namespace_requires_to_the_harness() {
    let source = "(ns clojure.core-test.conj\n  (:require [clojure.test :as t :refer [deftest is testing]]\n            [clojure.core-test.portability #?(:cljs :refer-macros :default :refer) [when-var-exists] :as p]\n            [clojure.string :as str]))\n(deftest x)\n";
    assert_eq!(
        route_namespace(source).unwrap(),
        "(ns clojure.core-test.conj (:require [suss.harness.test :as t] [clojure.core-test.portability :as p] [clojure.string :as str]) (:require-macros [suss.harness.portability-macros :as p :refer [when-var-exists]] [suss.harness.test-macros :as t :refer [deftest is testing]]))\n(deftest x)\n"
    );
    let functions =
        "(ns a (:require [clojure.core-test.portability :refer-macros [when-var-exists sleep]]))";
    assert_eq!(
        route_namespace(functions).unwrap(),
        "(ns a (:require [clojure.core-test.portability :refer [sleep]]) (:require-macros [suss.harness.portability-macros :refer [when-var-exists]]))"
    );
    assert_eq!(
        route_namespace("(ns a (:require [clojure.core-test.portability :as p]))").unwrap(),
        "(ns a (:require [clojure.core-test.portability :as p]) (:require-macros [suss.harness.portability-macros :as p]))"
    );
    // Splicing conditionals now resolve through the production reader.
    assert_eq!(
        route_namespace("(ns a #?@(:suss [(:require [b])]))"),
        Some("(ns a (:require [b]))".into())
    );
    // Genuinely unreadable sources stay failures for the namespace loader.
    assert_eq!(route_namespace("(ns a #?@(:suss 1))"), None);
}
