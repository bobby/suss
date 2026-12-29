//! Clojure case literal, dispatch and default semantics follow fresh JVM controls.
use suss_compile::portable_session::gc::*;
use suss_cli::{portable_macros::CompiledMacros, portable_session::Session};

fn observed(
    session: &mut Session,
    macros: &mut CompiledMacros,
    source: &str,
) -> Result<String, String> {
    let source = source.replace("(catch Throwable ", "(catch :default ");
    let source = format!("(pr-str (try {source} (catch :default e [:error (ex-message e)])))");
    let value = session
        .eval_with_macros(&source, macros)
        .map_err(|e| format!("{e:?}"))?;
    session.collect().map_err(|e| e.to_string())?;
    session
        .inspect(&value, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            let units = array
                .elems(&mut store)?
                .map(|v| v.unwrap_i32() as u16)
                .collect::<Vec<_>>();
            Ok(String::from_utf16(&units).unwrap())
        })
        .map_err(|e| e.to_string())
}

fn check_cases(fixtures: &[&str]) {
    let cases: Vec<(String, String)> = fixtures
        .iter()
        .flat_map(|fixture| serde_json::from_str::<Vec<(String, String)>>(fixture).unwrap())
        .collect();
    let mut failures = Vec::new();
    for phase in ["Runtime", "Macro"] {
        let mut session = if phase == "Runtime" {
            Session::new_repl().unwrap()
        } else {
            Session::new_macro().unwrap()
        };
        session.set_operation_fuel(100_000_000);
        let mut macros = CompiledMacros::new().unwrap();
        for (i, (source, expected)) in cases.iter().enumerate() {
            let actual = observed(&mut session, &mut macros, source);
            if actual.as_ref() != Ok(expected) {
                failures.push(format!(
                    "{phase} case{i}: {source}\nexpected {expected}\nactual {actual:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn case_dispatch_follows_primary_controls() {
    check_cases(&[include_str!(
        "../../../results/m12-case-dispatch/cases.json"
    )]);
}

fn check_aot_cases(fixtures: &[&str]) {
    use std::process::Command;
    let cases = fixtures.iter()
    .flat_map(|fixture| serde_json::from_str::<Vec<(String, String)>>(fixture).unwrap())
    .collect::<Vec<_>>();
    let dir = tempfile::tempdir().unwrap();
    let mut source = String::from("(ns caseprobe)\n");
    for (i, (expression, expected)) in cases.iter().enumerate() {
        let expression = expression.replace("(catch Throwable ", "(catch :default ");
        source.push_str(&format!("(def result{i} (= (pr-str (try {expression} (catch :default e [:error (ex-message e)]))) {expected:?}))\n"));
    }
    source.push_str("(def check (fn [unused] (cond\n");
    for i in 0..cases.len() {
        source.push_str(&format!("(not result{i}) {}\n", i + 1));
    }
    source.push_str(":else 0)))\n");
    std::fs::write(dir.path().join("probe.sus"), source).unwrap();
    std::fs::write(
        dir.path().join("probe.wit"),
        "package test:caseprobe; world w { export check: func(unused: u32) -> u32; }",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(dir.path())
        .args([
            "compile",
            "probe.sus",
            "-w",
            "probe.wit",
            "--export",
            "check=caseprobe/check",
            "-o",
            "probe.wasm",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(env!("CARGO_BIN_EXE_suss"))
        .current_dir(dir.path())
        .args(["run", "probe.wasm", "--invoke", "check", "--", "0"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first: usize = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap();
    assert_eq!(
        first,
        0,
        "AOT failed primary control: {:?}",
        first.checked_sub(1).and_then(|i| cases.get(i))
    );
}

#[test]
fn numeric_case_hash_follows_primary_hash_code() {
    check_cases(&[include_str!("../../../results/m12-case-dispatch/numeric-hash-cases.json")]);
}

#[test]
fn aot_executes_case_dispatch_controls() {
    check_aot_cases(&[include_str!("../../../results/m12-case-dispatch/aot-cases.json")]);
}

#[test]
fn aot_executes_numeric_case_hash_controls() {
    check_aot_cases(&[include_str!("../../../results/m12-case-dispatch/numeric-hash-cases.json")]);
}

#[test]
fn composite_case_hash_follows_primary_hash_code() {
    check_cases(&[include_str!("../../../results/m12-case-dispatch/composite-hash-cases.json")]);
}

#[test]
fn aot_executes_composite_case_hash_controls() {
    check_aot_cases(&[include_str!("../../../results/m12-case-dispatch/composite-hash-cases.json")]);
}

#[test]
fn case_default_formatter_matches_primary_str_calls() {
    check_cases(&[include_str!("../../../results/m12-case-dispatch/str-session-cases.json")]);
}

#[test]
fn aot_case_default_formatter_matches_primary_str_calls() {
    check_aot_cases(&[include_str!("../../../results/m12-case-dispatch/str-aot-cases.json")]);
}

#[test]
fn case_collision_callbacks_match_primary_controls() {
    check_cases(&[include_str!("../../../results/m12-case-dispatch/collision-cases.json")]);
}

#[test]
fn aot_case_collision_callbacks_match_primary_controls() {
    check_aot_cases(&[include_str!("../../../results/m12-case-dispatch/collision-cases.json")]);
}

#[test]
fn case_duplicate_diagnostics_match_primary_and_nan_constants_remain_distinct() {
    use suss_cli::portable_session::SessionError;
    let rows: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../results/m12-case-dispatch/duplicate-diagnostics.json")).unwrap();
    assert_eq!(rows.len(), 9);
    for phase in ["Runtime", "Macro"] {
        let mut session = if phase == "Runtime" { Session::new_repl().unwrap() } else { Session::new_macro().unwrap() };
        let mut macros = CompiledMacros::new().unwrap();
        for row in &rows {
            let source = row["source"].as_str().unwrap();
            if let Some(message) = row["compile_error"].as_str() {
                match session.eval_with_macros(source, &mut macros) {
                    Err(SessionError::Compile(error)) => {
                        assert!(error.message.contains(message), "{phase}: {source}: {error:?}");
                        assert!(error.span.start < error.span.end && error.span.end <= source.len(), "{phase}: {source}: {error:?}");
                    }
                    other => panic!("{phase}: {source}: expected compile error {message:?}, got {:?}", other.map(|_| "value")),
                }
            } else {
                assert_eq!(observed(&mut session, &mut macros, source).unwrap(), ":miss", "{phase}: {source}");
            }
        }
    }
}

#[test]
fn compiler_owned_case_does_not_grant_private_core_access_to_user_macros_or_results() {
    for phase in ["Runtime", "Macro"] {
        let mut session = if phase == "Runtime" { Session::new_repl().unwrap() } else { Session::new_macro().unwrap() };
        let mut macros = CompiledMacros::new().unwrap();
        let error = macros.define("(defmacro illicit [] (suss.core/case-hash-code 1))").err().expect("public define must stay unprivileged");
        assert!(error.to_string().contains("private"), "{phase}: {error}");
        for source in ["(case :hit :hit (suss.core/case-hash-code 1) nil)", "(case :miss :hit (suss.core/case-hash-code 1) nil)"] {
            let error = session.eval_with_macros(source, &mut macros).err().expect("caller result must stay unprivileged");
            assert!(error.to_string().contains("private"), "{phase}: {source}: {error}");
        }
    }
}

#[test]
fn macro_diagnostics_keep_native_messages_after_public_accessor_rebinding_and_recover() {
    let mut session = Session::new_repl().unwrap();
    let mut macros = CompiledMacros::new().unwrap();
    macros.enter_namespace("suss.core").unwrap();
    macros.define(r#"(defmacro broken [] (do (def ex-message (fn [x] (throw (ex-info "formatter called" {})))) (throw (ex-info "original macro failure" {}))))"#).unwrap();
    let error = session.eval_with_macros("(suss.core/broken)", &mut macros).err().expect("macro must throw");
    assert!(error.to_string().contains("original macro failure"), "{error}");
    assert!(!error.to_string().contains("formatter called"), "{error}");
    assert_eq!(observed(&mut session, &mut macros, "(case [1M] [1M] :recovered :miss)").unwrap(), ":recovered");
    macros.define("(defmacro opaque-failure [] (throw 42))").unwrap();
    let error = session.eval_with_macros("(suss.core/opaque-failure)", &mut macros).err().expect("unknown thrown value must fail");
    assert!(error.to_string().contains("Uncaught language exception"), "{error}");
    assert_eq!(observed(&mut session, &mut macros, "(+ 20 22)").unwrap(), "42");
}
