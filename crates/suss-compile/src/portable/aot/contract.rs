//! Report the actual outer contract, excluding private exports and the
//! synthetic imports of nested interface components. No change to grants.
use serde_json::{Value, json};
use wasmparser::{Parser, Payload};

pub(super) fn inspect(bytes: &[u8]) -> wasmparser::Result<Value> {
    let mut depth = 0;
    let mut imports = Vec::new();
    let mut exports = Vec::new();
    let mut modules = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload? {
            Payload::ModuleSection {
                unchecked_range, ..
            } => {
                if depth == 0 {
                    modules.push(unchecked_range.end - unchecked_range.start);
                }
                depth += 1;
            }
            Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            Payload::ComponentImportSection(s) if depth == 0 => {
                for item in s {
                    let i = item?;
                    imports.push(json!({"name":i.name.name,"implements":i.name.implements,
                    "kind":i.ty.kind().desc(),"reason":"fixed contract"}));
                }
            }
            Payload::ComponentExportSection(s) if depth == 0 => {
                for item in s {
                    let e = item?;
                    exports.push(json!({"name":e.name.name,"implements":e.name.implements,
                    "kind":e.kind.desc()}));
                }
            }
            _ => {}
        }
    }
    Ok(
        json!({"bytes":bytes.len(),"imports":imports,"exports":exports,
        "module_bytes":modules,"other_bytes":bytes.len() as u64 - modules.iter().sum::<u64>()}),
    )
}
