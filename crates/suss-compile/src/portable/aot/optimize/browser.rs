//! Optimize linked core modules independently. The component still owns
//! initialization, canonical lowering and async callbacks.
mod imports;
use super::{OptimizeConfig, rewrite_exports};
use std::collections::BTreeMap;
use wasm_encoder::{ExportKind, Section};
use wasmparser::{Parser, Payload, TypeRef, Validator, types::EntityType};

const PIN: &str = "suss.binaryen.keep.";

pub(crate) fn finish(
    mut bytes: Vec<u8>,
    config: OptimizeConfig,
    separate: bool,
) -> Result<Vec<u8>, String> {
    let strategy = if separate {
        bytes = super::optimize_sections(&bytes, config, true)?;
        if config.merge_sources {
            "source-group"
        } else {
            "per-module"
        }
    } else {
        "merged"
    };
    let settings = format!("{strategy}-{}", config.cache_key()?);
    wasm_encoder::CustomSection {
        name: super::BROWSER_OPTIMIZATION.into(),
        data: settings.as_bytes().into(),
    }
    .append_to(&mut bytes);
    Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .map_err(|e| format!("Invalid optimized browser component: {e}"))?;
    Ok(bytes)
}

/// Merge a verified, ordered source batch without closing the world over
/// core, bindings or host adapters. Internal link and slot imports must
/// resolve to earlier fragments. Imports from core stay external.
pub(crate) fn merge_sources(
    fragments: &[crate::portable::PreparedFragment],
    links: &mut Vec<BTreeMap<String, usize>>,
    load: Vec<u8>,
) -> Result<Vec<u8>, crate::portable::Diagnostic> {
    use super::error;
    let end = fragments.len();
    if end < 2
        || links[end..]
            .iter()
            .flat_map(|m| m.values())
            .any(|&i| i != 0)
    {
        return Err(error(
            "--merge-sources requires independent schema factories",
        ));
    }
    let mut group = Vec::new();
    let mut external = BTreeMap::new();
    for (i, fragment) in fragments.iter().enumerate().skip(1) {
        let imports = &links[i];
        for (name, &definer) in imports {
            if definer >= i {
                return Err(error(
                    "Application direct link must name an earlier fragment",
                ));
            }
            if definer == 0 {
                external.insert(name.clone(), 0);
            }
        }
        let module = super::rename_import_modules(&fragment.wasm, |name| {
            imports
                .get(name)
                .filter(|&&n| n != 0)
                .map(|n| format!("suss.fragment.{n}"))
        })?;
        group.push((format!("suss.fragment.{i}"), module));
    }
    group.push(("suss.load".into(), load));
    // wasm-merge can remove unused imports. Check the remaining types
    // against the batch before merging, including the public loader.
    let mut validator = Validator::new();
    let mut expected = Interface {
        imports: BTreeMap::new(),
        exports: BTreeMap::new(),
    };
    for (_, bytes) in &group {
        validator.reset();
        let api = interface(&mut validator, bytes).map_err(error)?;
        for (key, types) in api.imports {
            if !key.0.starts_with("suss.fragment.") {
                if let Some(old) = expected.imports.insert(key, types.clone())
                    && old != types
                {
                    return Err(error("Inconsistent application import types"));
                }
            }
        }
        // Only the ordered loader's interface is visible outside the group.
        expected.exports = api.exports;
    }
    let directory =
        tempfile::tempdir().map_err(|e| error(format!("Creating Binaryen directory: {e}")))?;
    let merged = super::merge_modules(directory.path(), &super::binaryen()?.merge, &group)?;
    let merged = imports::coalesce(&merged).map_err(error)?;
    validator.reset();
    let api = interface(&mut validator, &merged).map_err(error)?;
    if api.exports != expected.exports
        || api
            .imports
            .iter()
            .any(|(key, types)| expected.imports.get(key) != Some(types))
    {
        return Err(error(
            "Binaryen changed the application group's external interface",
        ));
    }
    links.splice(1..end, [external]);
    Ok(merged)
}

#[derive(PartialEq)]
struct Interface {
    imports: BTreeMap<(String, String), Vec<EntityType>>,
    exports: BTreeMap<String, EntityType>,
}

fn interface(validator: &mut Validator, bytes: &[u8]) -> Result<Interface, String> {
    if !Parser::is_core_wasm(bytes) {
        return Err("Expected a core module".into());
    }
    let types = validator
        .validate_all(bytes)
        .map_err(|e| format!("Invalid browser module: {e}"))?;
    let types = types.as_ref();
    let mut imports = BTreeMap::<_, Vec<_>>::new();
    for (m, n, ty) in types.core_imports().expect("core module") {
        imports
            .entry((m.to_owned(), n.to_owned()))
            .or_default()
            .push(ty);
    }
    let exports = types
        .core_exports()
        .expect("core module")
        .map(|(n, ty)| (n.to_owned(), ty))
        .collect();
    Ok(Interface { imports, exports })
}

/// Binaryen removes unused imports by default. Temporary re-exports make
/// those imports observable during optimization, without adding wrappers.
pub(super) fn transform(
    raw: &[u8],
    optimize: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let mut validator = Validator::new();
    let before = interface(&mut validator, raw)?;
    if before.exports.keys().any(|name| name.starts_with(PIN)) {
        return Err("Reserved browser optimization export name".into());
    }
    let mut next = [0; 5];
    let mut pins = wasm_encoder::ExportSection::new();
    for section in Parser::new(0).parse_all(raw) {
        if let Payload::ImportSection(imports) = section.map_err(|e| e.to_string())? {
            for import in imports.into_imports() {
                let kind = match import.map_err(|e| e.to_string())?.ty {
                    TypeRef::Func(_) => ExportKind::Func,
                    TypeRef::Global(_) => ExportKind::Global,
                    TypeRef::Memory(_) => ExportKind::Memory,
                    TypeRef::Table(_) => ExportKind::Table,
                    TypeRef::Tag(_) => ExportKind::Tag,
                    _ => return Err("Unsupported browser import kind".into()),
                };
                let index = &mut next[kind as usize];
                pins.export(&format!("{PIN}{}", pins.len()), kind, *index);
                *index += 1;
            }
            break;
        }
    }
    let pinned =
        super::exports_with(raw, pins, |name| Some(name.to_owned())).map_err(|e| e.message)?;
    let optimized = optimize(&pinned)?;
    if !Parser::is_core_wasm(&optimized) {
        return Err("Binaryen did not return a browser core module".into());
    }
    let bytes = rewrite_exports(&optimized, |name| {
        (!name.starts_with(PIN)).then(|| name.to_owned())
    })
    .map_err(|e| e.message)?;
    // Reset keeps the type interner, so IDs compare structural types across
    // modules even if Binaryen renumbers the recursive groups.
    validator.reset();
    if before != interface(&mut validator, &bytes)? {
        return Err("Binaryen changed browser import or export signatures".into());
    }
    Ok(bytes)
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    use super::*;

    #[test]
    fn preserve_unused_imports_without_an_existing_export_section() {
        let original = wat::parse_str(
            r#"(module
            (import "host" "tick" (func))
            (import "host" "other" (func))
            (import "host" "state" (global i32))
            (func $start call 0)
            (start $start))"#,
        )
        .unwrap();
        let output = transform(&original, |bytes| {
            assert_eq!(interface(&mut Validator::new(), bytes)?.exports.len(), 3);
            Ok(bytes.to_vec())
        })
        .unwrap();
        assert!(
            interface(&mut Validator::new(), &output)
                .unwrap()
                .exports
                .is_empty()
        );
    }

    #[test]
    fn reject_truncated_optimizer_output_before_copying_code() {
        let module = wat::parse_str("(module (func))").unwrap();
        let mut truncated = module.clone();
        truncated.pop();
        let err = transform(&module, |_| Ok(truncated)).unwrap_err();
        assert!(err.contains("Truncated module section"), "{err}");
        assert!(rewrite_exports(&[0; 7], |_| None).is_err());
    }

    #[test]
    fn reject_valid_modules_with_a_different_callback_or_export_type() {
        let original = wat::parse_str(
            r#"(module
            (import "host" "wake" (func (param i32)))
            (func (export "run") (result i32) i32.const 0))"#,
        )
        .unwrap();
        for changed in [
            r#"(module (func (export "run") (result i32) i32.const 0))"#,
            r#"(module (import "host" "wake" (func (param i64)))
                (func (export "run") (result i32) i32.const 0))"#,
            r#"(module (import "host" "wake" (func (param i32)))
                (func (export "run") (result i64) i64.const 0))"#,
        ] {
            let err = transform(&original, |_| Ok(wat::parse_str(changed).unwrap())).unwrap_err();
            assert!(err.contains("signatures"), "{err}");
        }
    }
}
