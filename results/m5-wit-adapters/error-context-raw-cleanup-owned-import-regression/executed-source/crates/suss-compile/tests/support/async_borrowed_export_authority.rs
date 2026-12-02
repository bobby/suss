//! Phase-only evidence: supported scopes reach user Macro expansion, while
//! invalid selected declarations and mappings reject before that effect.
use super::*;

fn diagnostic(wit: &str, options: &AotOptions) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let path = dir.path().join("api.wit");
    std::fs::write(
        &source,
        "(ns app) (defmacro effect [] (throw \"incoming-borrow-macro-effect\")) (effect)",
    )
    .unwrap();
    std::fs::write(&path, wit).unwrap();
    compile_file_with_options(&source, &path, Some("api"), &[], options).unwrap_err()
}

#[test]
fn selected_incoming_borrow_authority_precedes_user_macro_effects() {
    let mut positives = 0;
    let mut negatives = 0;
    for profile in ["scalar", "nested", "method", "static"] {
        for canonical in [false, true] {
            let wit = schema(profile, canonical);
            let selected = options(profile, canonical);
            let positive = diagnostic(&wit, &selected);
            assert!(
                positive.contains("Compiled macro expansion failed"),
                "supported {profile}/{canonical}: {positive}"
            );
            positives += 1;
            let mut missing_export = selected.clone();
            missing_export.exports.pop();
            let mut unknown_export = selected.clone();
            unknown_export.exports[0].0 = "absent-export".into();
            let mut missing_import = selected.clone();
            missing_import.async_imports.pop();
            let mut protected = selected.clone();
            protected.async_imports[0].source =
                Symbol::namespaced("suss.resource", "await-borrows");
            let unsupported = wit.replace(
                "interface storage {",
                "interface storage { type unused = future<u64>; ",
            );
            for (name, declaration, mapping, expected) in [
                (
                    "missing export",
                    &wit,
                    &missing_export,
                    "must name every selected callable",
                ),
                (
                    "unknown export",
                    &wit,
                    &unknown_export,
                    "does not name the selected callable",
                ),
                (
                    "missing import",
                    &wit,
                    &missing_import,
                    "must name every selected callable",
                ),
                (
                    "protected resource API",
                    &wit,
                    &protected,
                    "cannot replace resource lifetime bindings",
                ),
                (
                    "unused future declaration",
                    &unsupported,
                    &selected,
                    "future boundary adapters remain unimplemented",
                ),
            ] {
                let error = diagnostic(declaration, mapping);
                assert!(
                    error.contains(expected),
                    "{profile}/{canonical}/{name}: {error}"
                );
                assert!(
                    !error.contains("Compiled macro expansion failed"),
                    "premature user Macro {profile}/{canonical}/{name}: {error}"
                );
                negatives += 1;
            }
            println!(
                "incoming-borrow-authority profile={profile} canonical={canonical} positive-Macro-witness=true invalid-cases=5 before-user-effects=true runtime-execution=false"
            );
        }
    }
    assert_eq!((positives, negatives), (8, 40));
    println!(
        "incoming-borrow-authority positive-witnesses={positives} invalid-cases={negatives} compiler-source-sha256={} runtime-execution=false",
        suss_compile::compiler_source_sha256()
    );
}
