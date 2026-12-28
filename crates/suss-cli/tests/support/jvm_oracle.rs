//! Check Suss against a corpus that scripts/oracle.py recorded on JVM
//! Clojure (#597). A value case must print as JVM Clojure printed it,
//! after a GC with the value rooted; a case JVM Clojure threw on (`threw`)
//! must throw at run time. A JVM private Var access error instead requires
//! the same compiler diagnostic. A Suss-only case
//! ("oracle": "suss") pins Suss's own value for a platform choice or an
//! internal, evaluated as core when it is "privileged". A corpus's
//! `known-failures` maps case ids to the issue tracking each difference;
//! those cases must still differ, so a fix is noticed. Cases expand with
//! compiled macros, as the REPL's do, or through the bootstrap lowering of
//! plain `Session::eval`.
#![allow(dead_code)]
use suss_compile::portable_session::gc::*;
use suss_compile::portable_macros::CompiledMacros;
use suss_compile::portable_session::{Session, SessionError};

/// Why a case produced no printed value: `thrown` when it threw at run time,
/// otherwise it failed to compile or the session faulted.
#[derive(Debug)]
pub struct Failure {
    pub thrown: bool,
    diagnostic: Option<String>,
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", if self.thrown { "threw: " } else { "" }, self.message)
    }
}

impl From<SessionError> for Failure {
    fn from(error: SessionError) -> Self {
        let diagnostic = match &error {
            SessionError::Compile(error) => Some(error.message.clone()),
            _ => None,
        };
        Failure { diagnostic, thrown: matches!(error, SessionError::Language(_)), message: error.to_string() }
    }
}

/// The UTF-16 code units of the string that `source` evaluates to.
fn eval_string(session: &mut Session, source: &str, privileged: bool) -> Result<Vec<u16>, Failure> {
    let value = if privileged { session.eval_privileged(source) } else { session.eval(source) }?;
    session
        .inspect(&value, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            Ok(array.elems(&mut store)?.map(|v| v.unwrap_i32() as u16).collect::<Vec<_>>())
        })
        .map_err(Failure::from)
}

/// A case's expected printed value as UTF-16 code units; `expected-utf16`
/// holds one with a lone surrogate, which a JSON string can't.
fn expected_units(case: &serde_json::Value) -> Vec<u16> {
    match case["expected"].as_str() {
        Some(text) => text.encode_utf16().collect(),
        None => case["expected-utf16"].as_array().unwrap().iter().map(|unit| unit.as_u64().unwrap() as u16).collect(),
    }
}

/// How Suss prints the value of `source` once a GC has run with only a var
/// holding it, or its error. Source expands with `macros`, as the REPL's
/// does. A privileged case (a Suss-only probe of core internals) evaluates
/// as core.
pub fn outcome(session: &mut Session, macros: &mut CompiledMacros, source: &str, privileged: bool) -> Result<Vec<u16>, Failure> {
    evaluate(session, Some(macros), source, privileged)
}

/// [`outcome`], or with no `macros` through plain `Session::eval`, whose
/// bootstrap lowers the core control macros itself.
fn evaluate(session: &mut Session, macros: Option<&mut CompiledMacros>, source: &str, privileged: bool) -> Result<Vec<u16>, Failure> {
    let source = format!("(def oracle-value (do {source}\n))");
    match macros {
        _ if privileged => session.eval_privileged(&source),
        Some(macros) => session.eval_with_macros(&source, macros),
        None => session.eval(&source),
    }?;
    session.collect().unwrap();
    eval_string(session, "(pr-str oracle-value)", privileged)
}

/// Evaluate a prelude one top-level form at a time, as the recorder loads it,
/// so a form such as `ns` can come after others.
pub fn load_prelude(session: &mut Session, macros: &mut CompiledMacros, prelude: &str) {
    for form in suss_reader::forms::read_forms(prelude).unwrap() {
        let source = &prelude[form.span.clone()];
        if source.starts_with("(defmacro ") {
            macros.define(source).unwrap_or_else(|error| panic!("prelude macro {source}: {error}"));
            continue;
        }
        session.eval_with_macros(source, macros).unwrap_or_else(|error| panic!("prelude form {source}: {error}"));
    }
}

/// Evaluate the corpus's prelude, if any, then every case in `session`, in
/// corpus order as the recorder did, and fail listing each unexpected
/// difference.
pub fn assert_matches_jvm(corpus: &str, prelude: Option<&str>, session: &mut Session) {
    let mut macros = CompiledMacros::new().unwrap();
    if let Some(prelude) = prelude {
        load_prelude(session, &mut macros, prelude);
    }
    let (failures, total) = differences(corpus, session, &mut macros);
    assert!(failures.is_empty(), "{} of {total} cases differ:\n{}", failures.len(), failures.join("\n"));
}

/// Evaluate every case with plain `Session::eval`, through the bootstrap
/// lowering of the core macros rather than compiled ones, and fail listing
/// each unexpected difference. `bootstrap_known` maps the ids of cases that
/// differ only on this path to their issues.
pub fn assert_bootstrap_matches_jvm(corpus: &str, session: &mut Session, bootstrap_known: &[(&str, &str)]) {
    let (failures, total) = compare(corpus, session, None, bootstrap_known);
    assert!(failures.is_empty(), "{} of {total} cases differ on the bootstrap path:\n{}", failures.len(), failures.join("\n"));
}

/// The cases that differ without a known-failure entry, or match despite
/// one, and the number of cases.
pub fn differences(corpus: &str, session: &mut Session, macros: &mut CompiledMacros) -> (Vec<String>, usize) {
    compare(corpus, session, Some(macros), &[])
}

fn compare(corpus: &str, session: &mut Session, mut macros: Option<&mut CompiledMacros>, extra_known: &[(&str, &str)]) -> (Vec<String>, usize) {
    let corpus: serde_json::Value = serde_json::from_str(corpus).unwrap();
    let mut known = corpus["known-failures"].as_object().cloned().unwrap_or_default();
    known.extend(extra_known.iter().map(|(id, issue)| (id.to_string(), serde_json::json!(issue))));
    let cases = corpus["cases"].as_array().unwrap();
    let mut failures = vec![];
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let threw = case["threw"].as_str();
        let expected = if threw.is_some() { vec![] } else { expected_units(case) };
        let actual = evaluate(session, macros.as_deref_mut(), source, case["privileged"] == true);
        // The harness unwraps CompilerException to its cause. Only this
        // specific diagnostic denotes a compile error, never a runtime throw.
        let private_var = threw.and_then(|text| text.strip_prefix("java.lang.IllegalStateException: "))
            .filter(|message| message.starts_with("var: #'") && message.ends_with(" is not public"));
        // Syntax errors must fail during analysis with the same diagnostic,
        // never via an unrelated exception at runtime.
        let syntax = threw.and_then(|text| text.split_once(": ")).map(|(_,message)| message)
            .filter(|message| message.starts_with("Call to clojure.core/") && message.ends_with(" did not conform to spec.")
                || message.starts_with("Can't supply default value for required key:")
                || message.ends_with("binding symbols can only appear before '&', use keys after")
                || matches!(*message, "form must contain at least one of :select :excess :missing :all" | "expected a map"));
        let matches = match &actual {
            Err(failure) if syntax.is_some() => failure.diagnostic.as_deref() == syntax,
            Err(failure) if private_var.is_some() => failure.diagnostic.as_deref() == private_var,
            Ok(actual) => threw.is_none() && *actual == expected,
            Err(failure) => threw.is_some() && failure.thrown,
        };
        match (matches, known.get(id)) {
            (true, None) | (false, Some(_)) => {}
            (true, Some(issue)) => failures.push(format!("{id}: now matches; remove it from known-failures ({issue})")),
            (false, None) => failures.push(format!(
                "{id}: {source}\n  expected: {}\n  Suss:     {}",
                threw.map(|threw| format!("a throw, as JVM Clojure's {threw}")).unwrap_or_else(|| String::from_utf16_lossy(&expected)),
                match actual {
                    Ok(units) => String::from_utf16_lossy(&units),
                    Err(failure) => failure.to_string(),
                }
            )),
        }
        session.collect().unwrap();
    }
    (failures, cases.len())
}
