//! Generate declarations and the loader's conversion table in a single pass.
use super::Files;
use serde_json::{Value, json};
use wit_parser::{Function, Resolve, Type, TypeDefKind, WorldItem};

pub(crate) fn camel(s: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in s.chars() {
        if c == '-' {
            upper = true;
            continue;
        }
        out.push(if upper { c.to_ascii_uppercase() } else { c });
        upper = false;
    }
    out
}

fn value(resolve: &Resolve, ty: Type) -> Result<(&'static str, &'static str), String> {
    use Type::*;
    Ok(match ty {
        Bool => ("bool", "boolean"),
        U8 => ("u8", "number"),
        S8 => ("s8", "number"),
        U16 => ("u16", "number"),
        S16 => ("s16", "number"),
        U32 => ("u32", "number"),
        S32 => ("s32", "number"),
        U64 => ("u64", "bigint"),
        S64 => ("s64", "bigint"),
        F32 => ("f32", "number"),
        F64 => ("f64", "number"),
        String => ("string", "string"),
        Char => ("char", "string"),
        Id(id) => match &resolve.types[id].kind {
            TypeDefKind::Type(ty) => return value(resolve, *ty),
            TypeDefKind::List(Type::U8) => ("bytes", "Uint8Array"),
            other => return Err(format!("Unsupported browser WIT type {}", other.as_str())),
        },
        _ => return Err(format!("Unsupported browser WIT type {ty:?}")),
    })
}

// Async imports always receive a result pointer. Derive discriminant payload
// offsets from the same wasm32 canonical layouts as the component compiler.
fn completion(
    resolve: &Resolve,
    sizes: &wit_parser::SizeAlign,
    ty: Option<Type>,
) -> Result<(Value, String), String> {
    use wit_parser::Int;
    if let Some(Type::Id(id)) = ty {
        match &resolve.types[id].kind {
            TypeDefKind::Type(inner) => return completion(resolve, sizes, Some(*inner)),
            TypeDefKind::Option(inner) => {
                let (item, ts) = completion(resolve, sizes, Some(*inner))?;
                if item.get("option").is_some() {
                    return Err(
                        "Nested optional browser host responses require an explicit tag".into(),
                    );
                }
                let offset = sizes
                    .payload_offset(Int::U8, [None, Some(inner)])
                    .size_wasm32();
                return Ok((
                    json!({"option":item,"offset":offset}),
                    format!("{ts} | undefined"),
                ));
            }
            TypeDefKind::Result(r) => {
                let (ok, ot) = completion(resolve, sizes, r.ok)?;
                let (err, et) = completion(resolve, sizes, r.err)?;
                let offset = sizes
                    .payload_offset(Int::U8, [r.ok.as_ref(), r.err.as_ref()])
                    .size_wasm32();
                return Ok((
                    json!({"ok":ok,"err":err,"offset":offset}),
                    format!(r#"{{tag: "ok", val: {ot}}} | {{tag: "err", val: {et}}}"#),
                ));
            }
            _ => (),
        }
    }
    let (kind, ts) = ty
        .map(|t| value(resolve, t))
        .transpose()?
        .unwrap_or(("void", "void"));
    Ok((json!(kind), ts.into()))
}

fn function(
    resolve: &Resolve,
    sizes: &wit_parser::SizeAlign,
    f: &Function,
    key: &str,
    import: bool,
    ts: &mut String,
) -> Result<Value, String> {
    use wit_parser::abi::AbiVariant::*;
    let variant = match (import, f.kind.is_async()) {
        (true, true) => GuestImportAsync,
        (true, false) => GuestImport,
        (false, true) => GuestExportAsync,
        (false, false) => GuestExport,
    };
    if resolve.wasm_signature(variant, f).indirect_params {
        return Err(format!(
            "Browser function {key} requires indirect parameters"
        ));
    }
    let mut params = Vec::new();
    let mut args = Vec::new();
    for (i, p) in f.params.iter().enumerate() {
        let (kind, ty) = value(resolve, p.ty)?;
        params.push(kind);
        args.push(format!("arg{i}: {ty}"));
    }
    let asynchronous = f.kind.is_async();
    let (result, ty) = if asynchronous && import {
        args.push("signal: AbortSignal".into());
        completion(resolve, sizes, f.result)?
    } else {
        let (kind, ty) = f
            .result
            .map(|t| value(resolve, t))
            .transpose()?
            .unwrap_or(("void", "void"));
        (json!(kind), ty.to_owned())
    };
    let ret = if asynchronous {
        format!("Promise<{ty}>")
    } else {
        ty.to_owned()
    };
    ts.push_str(&format!("  {key:?}({}): {ret};\n", args.join(", ")));
    Ok(json!({"key":key,"params":params,"result":result,"async":asynchronous}))
}

pub(super) fn decode(bytes: &[u8], files: &mut Files) -> Result<Value, String> {
    let wit_component::DecodedWasm::Component(resolve, world) =
        wit_component::decode(bytes).map_err(|e| format!("Browser world: {e:#}"))?
    else {
        return Err("Expected a compiled Suss component".into());
    };
    let mut sizes = wit_parser::SizeAlign::default();
    sizes.fill(&resolve);
    let world = &resolve.worlds[world];
    let mut ts = String::from("export interface ImportObject {\n");
    let mut imports = json!({});
    for (key, item) in &world.imports {
        let name = resolve.name_world_key(key);
        if name.starts_with("wasi:filesystem/") || name.starts_with("wasi:sockets/") {
            return Err(format!("Unsupported browser capability {name}"));
        }
        match item {
            WorldItem::Function(f) => {
                imports[&name] = function(&resolve, &sizes, f, &name, true, &mut ts)?
            }
            WorldItem::Interface { id, .. } => {
                ts.push_str(&format!("  {name:?}: {{\n"));
                let mut methods = json!({});
                for (method, f) in &resolve.interfaces[*id].functions {
                    ts.push_str("  ");
                    methods[method] = function(&resolve, &sizes, f, &camel(method), true, &mut ts)?;
                }
                imports[&name] = methods;
                ts.push_str("  };\n");
            }
            WorldItem::Type { .. } => (),
        }
    }
    ts.push_str("}\nexport interface Root {\n  _util: { stop(): void; message(error: unknown): string };\n");
    let mut exports = json!({});
    for (key, item) in &world.exports {
        let name = resolve.name_world_key(key);
        match item {
            WorldItem::Function(f) => {
                if camel(&name) == "then" {
                    return Err(
                        "Browser export 'then' would turn the initialized module into a thenable"
                            .into(),
                    );
                }
                exports[&name] = function(&resolve, &sizes, f, &camel(&name), false, &mut ts)?
            }
            WorldItem::Type { .. } => (),
            _ => {
                return Err(format!(
                    "Browser world needs freestanding exports, found {name}"
                ));
            }
        }
    }
    ts.push_str("}\n");
    files.insert("bindings.d.ts".into(), ts.into_bytes());
    Ok(json!({"imports":imports,"exports":exports}))
}
