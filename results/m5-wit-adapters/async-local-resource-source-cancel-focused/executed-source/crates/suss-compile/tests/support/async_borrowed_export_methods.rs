//! Actual resource-method receiver borrows through two exported interfaces.
//! Suspension uses the native provider's existing borrowed read-async method.
use super::*;

fn compile_methods(canonical: bool) -> Vec<u8> {
    let api = API.replace(
        "read-async:async func(ticket:u32)->u64;",
        "read-async:async func(ticket:u32)->u64; inspect:async func(ticket:u32)->tuple<u32,u64>;",
    ).replace(
        "export run:async func(owner:borrow<counter>,ticket:u32)->tuple<u32,u64>;\n export run-alt:async func(owner:borrow<counter>,ticket:u32)->tuple<u32,u64>;",
        "export service:storage; export mirror:storage;",
    );
    assert!(!api.contains("export run:"));
    // Root controls have no resource parameter and need no world-level type use.
    // Keep a single actual selected provider for each named/canonical profile.
    assert!(api.contains("import storage;use storage.{counter};"));
    let api = api.replace(
        "import storage;use storage.{counter};",
        if canonical {
            "import storage;"
        } else {
            "import maker:storage;"
        },
    );
    let provider = if canonical { STORAGE } else { "maker" };
    let source = format!(
        r#"{SOURCE}
(defn open [value] (host/open value))
(defn read [owner] (host/read owner))
(defn identity [owner] (host/identity owner))
(defn read-async-export [owner ticket] (future (await (host/read-async owner ticket))))
"#
    );
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&input, source).unwrap();
    std::fs::write(&wit, &api).unwrap();
    let mut exports = vec![("retained".into(), Symbol::namespaced("app", "retained"))];
    for alias in ["service", "mirror"] {
        for (member, name) in [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
            ("[method]counter.read-async", "read-async-export"),
            ("[method]counter.inspect", "run"),
        ] {
            exports.push((format!("{alias}#{member}"), Symbol::namespaced("app", name)));
        }
    }
    let options = AotOptions {
        exports,
        imports: [
            ("[constructor]counter", "open"),
            ("[method]counter.read", "read"),
            ("[method]counter.identity", "identity"),
        ]
        .into_iter()
        .map(|(member, name)| {
            (
                format!("{provider}#{member}"),
                Symbol::namespaced("host", name),
            )
        })
        .collect(),
        async_imports: [("read-async", "read-async"), ("inspect", "unused-inspect")]
            .into_iter()
            .map(|(member, name)| AsyncImportMapping {
                wit_name: format!("{provider}#[method]counter.{member}"),
                source: Symbol::namespaced("host", name),
            })
            .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let package = resolve.push_str("api.wit", &api).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        let mut paths = vec![];
        for (key, item) in items {
            let name = resolve.name_world_key(key);
            match item {
                wit_parser::WorldItem::Interface { id, .. } => {
                    for (member, function) in &resolve.interfaces[*id].functions {
                        paths.push(format!("{name}#{member}"));
                        if function.kind.is_async() {
                            assert!(matches!(
                                function.kind,
                                wit_parser::FunctionKind::AsyncMethod(_)
                            ));
                            let wit_parser::Type::Id(ty) = function.params[0].ty else {
                                panic!("implicit receiver missing")
                            };
                            assert!(matches!(
                                resolve.types[ty].kind,
                                wit_parser::TypeDefKind::Handle(wit_parser::Handle::Borrow(_))
                            ));
                        }
                    }
                }
                wit_parser::WorldItem::Function(_) => paths.push(name),
                wit_parser::WorldItem::Type { .. } => (),
            }
        }
        let mut mapped = if importing {
            options
                .imports
                .iter()
                .map(|x| x.0.clone())
                .chain(options.async_imports.iter().map(|x| x.wit_name.clone()))
                .collect::<Vec<_>>()
        } else {
            options
                .exports
                .iter()
                .map(|x| x.0.clone())
                .collect::<Vec<_>>()
        };
        paths.sort();
        mapped.sort();
        assert_eq!(paths, mapped);
    }
    assert_eq!(options.exports.len(), 11);
    println!(
        "public-file-aot incoming-borrow-methods canonical={canonical} complete-selected-imports=5 complete-selected-exports=11 implicit-AsyncMethod-receivers=true exported-aliases=2 compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&input, &wit, Some("api"), &[], &options).unwrap()
}

#[test]
fn exported_implicit_receivers_keep_caller_ownership_through_nested_pending_methods() {
    for canonical in [false, true] {
        execute_lifetimes(
            compile_methods(canonical),
            true,
            if canonical { STORAGE } else { "maker" },
        );
    }
}
