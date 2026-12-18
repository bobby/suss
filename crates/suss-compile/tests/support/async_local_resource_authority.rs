//! Selected local resource declarations and mappings precede user Macro effects.
//! Original Suss fixture, MIT OR Apache-2.0.
use super::*;
const EFFECT: &str =
    "(ns app) (defmacro effect [] (throw \"local-resource-macro-effect\")) (effect)";
fn reject(schema: &str, mapped: &AotOptions) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&source, EFFECT).unwrap();
    std::fs::write(&wit, schema).unwrap();
    compile_file_with_options(&source, &wit, Some("api"), &[], mapped).unwrap_err()
}
#[test]
fn local_resource_selection_validates_before_user_macro_effects() {
    let (mut positives, mut negatives) = (0, 0);
    for profile in [
        Profile::Method,
        Profile::Static,
        Profile::Borrow,
        Profile::Own,
    ] {
        for canonical in [false, true] {
            for pending in [false, true] {
                let path = if canonical { CANONICAL } else { "api" };
                let schema = wit(profile, canonical, pending);
                let mapped = options(profile, path, pending);
                let error = reject(&schema, &mapped);
                assert!(
                    error.contains("Compiled macro expansion failed"),
                    "supported local {:?}/{canonical}/{pending}: {error}",
                    profile
                );
                positives += 1;
                let mut missing = mapped.clone();
                missing.exports.pop();
                let mut unknown = mapped.clone();
                unknown.exports[0].0 = "absent-export".into();
                let mut missing_import = mapped.clone();
                missing_import.imports.pop();
                for operation in [
                    "create",
                    "task-scope-open",
                    "task-scope-next",
                    "owner-status",
                ] {
                    let mut protected = mapped.clone();
                    protected.imports[0].1 = Symbol::namespaced("suss.resource", operation);
                    let error = reject(&schema, &protected);
                    assert!(
                        error.contains("cannot replace resource lifetime bindings")
                            && !error.contains("Compiled macro expansion failed"),
                        "{profile:?}/{canonical}/{pending}/{operation}: {error}"
                    );
                    negatives += 1;
                }
                for (name, selection, expected) in [
                    (
                        "missing selected member",
                        missing,
                        if !pending && !matches!(profile, Profile::Own) {
                            "does not name the selected callable"
                        } else {
                            "must name every selected callable"
                        },
                    ),
                    (
                        "unknown selected member",
                        unknown,
                        "does not name the selected callable",
                    ),
                    (
                        "missing selected import",
                        missing_import,
                        "must name every selected callable",
                    ),
                ] {
                    let error = reject(&schema, &selection);
                    assert!(
                        error.contains(expected),
                        "{:?}/{canonical}/{pending}/{name}: {error}",
                        profile
                    );
                    assert!(
                        !error.contains("Compiled macro expansion failed"),
                        "premature Macro effect: {error}"
                    );
                    negatives += 1;
                }
                println!(
                    "local-resource-authority profile={} canonical={canonical} pending={pending} positive-Macro-witness=true invalid-cases=7 before-user-effects=true Source-sha256={:x} WIT-sha256={:x} runtime-execution=false",
                    profile.label(),
                    Sha256::digest(EFFECT),
                    Sha256::digest(&schema)
                );
            }
        }
    }
    assert_eq!((positives, negatives), (16, 112));
    println!(
        "local-resource-authority positive-witnesses={positives} invalid-cases={negatives} compiler-source-sha256={} runtime-execution=false",
        suss_compile::compiler_source_sha256()
    );
}
