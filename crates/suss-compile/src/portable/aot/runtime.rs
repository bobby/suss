//! Slice the import-free ABI only after all consumers have been assembled.
//! Retain the shared recursive type universe, globals, tags and numeric
//! scratch storage. Function indices are private to this one core module.
use std::collections::BTreeSet;
use wasm_encoder::{
    self as enc,
    reencode::{Error, Reencode},
};
use wasmparser::{self as p, Operator, Parser, Payload};

type Failure = Box<dyn std::error::Error>;

pub(super) fn specialize(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    slice(&bytes).map_err(|e| format!("Cannot specialize Runtime ABI: {e}"))
}

fn slice(bytes: &[u8]) -> Result<Vec<u8>, Failure> {
    let mut roots = BTreeSet::new();
    let mut sections = Vec::new();
    let mut depth = 0;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload?;
        if depth == 0 {
            if let Some((id, range)) = payload.as_section() {
                sections.push((id, &bytes[range.start as usize..range.end as usize]));
            }
        }
        match payload {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) if depth > 0 => depth -= 1,
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let import = import?;
                    if import.module == "suss.runtime" {
                        roots.insert(import.name);
                    }
                }
            }
            Payload::ComponentAliasSection(section) => {
                for alias in section {
                    if let p::ComponentAlias::CoreInstanceExport { name, .. } = alias? {
                        roots.insert(name);
                    }
                }
            }
            _ => {}
        }
    }
    let runtime = crate::runtime_abi::module();
    let mut output = enc::Component::new();
    let mut found = false;
    for (id, data) in sections {
        if id == enc::ComponentSectionId::CoreModule as u8 && data == runtime {
            let module = reduce(data, &roots)?;
            output.section(&enc::RawSection { id, data: &module });
            found = true;
        } else {
            output.section(&enc::RawSection { id, data });
        }
    }
    if !found {
        return Err("Missing standalone Runtime module".into());
    }
    let bytes = output.finish();
    p::Validator::new_with_features(p::WasmFeatures::all()).validate_all(&bytes)?;
    Ok(bytes)
}

// With no tables, imports or active elements, every internal function
// reference originates in a global initializer or a reachable function.
// Dynamic call_ref targets supplied by other modules are unchanged.
fn references(ops: p::OperatorsReader<'_>, work: &mut Vec<u32>) -> Result<(), Failure> {
    for op in ops {
        match op? {
            Operator::Call { function_index }
            | Operator::ReturnCall { function_index }
            | Operator::RefFunc { function_index } => work.push(function_index),
            _ => {}
        }
    }
    Ok(())
}

fn reduce(bytes: &[u8], roots: &BTreeSet<&str>) -> Result<Vec<u8>, Failure> {
    let mut work = Vec::new();
    let mut bodies = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload? {
            Payload::ImportSection(_) | Payload::TableSection(_) | Payload::StartSection { .. } => {
                return Ok(bytes.to_vec());
            }
            Payload::CustomSection(section) if section.name() == "name" => {
                return Ok(bytes.to_vec());
            }
            Payload::GlobalSection(section) => {
                for g in section {
                    references(g?.init_expr.get_operators_reader(), &mut work)?;
                }
            }
            Payload::ExportSection(section) => {
                for export in section {
                    let e = export?;
                    if e.kind == p::ExternalKind::Func && roots.contains(e.name) {
                        work.push(e.index)
                    }
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            _ => {}
        }
    }
    let mut live = vec![false; bodies.len()];
    while let Some(index) = work.pop() {
        let idx = index as usize;
        if !std::mem::replace(&mut live[idx], true) {
            references(bodies[idx].get_operators_reader()?, &mut work)?;
        }
    }
    let mut next = 0..;
    let indices = live
        .into_iter()
        .map(|keep| if keep { next.next() } else { None })
        .collect();
    let mut module = enc::Module::new();
    Remap { indices, roots }
        .parse_core_module(&mut module, Parser::new(0), bytes)
        .map_err(|e| format!("{e:?}"))?;
    Ok(module.finish())
}

struct Remap<'a> {
    indices: Vec<Option<u32>>,
    roots: &'a BTreeSet<&'a str>,
}

impl Reencode for Remap<'_> {
    type Error = &'static str;

    fn function_index(&mut self, index: u32) -> Result<u32, Error<Self::Error>> {
        self.indices[index as usize].ok_or(Error::UserError("Unresolved Runtime function"))
    }

    fn parse_function_section(
        &mut self,
        out: &mut enc::FunctionSection,
        section: p::FunctionSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        for (idx, ty) in section.into_iter().enumerate() {
            let ty = ty?;
            if self.indices[idx].is_some() {
                out.function(ty);
            }
        }
        Ok(())
    }

    fn parse_export(
        &mut self,
        out: &mut enc::ExportSection,
        e: p::Export<'_>,
    ) -> Result<(), Error<Self::Error>> {
        if e.kind != p::ExternalKind::Func || self.roots.contains(e.name) {
            enc::reencode::utils::parse_export(self, out, e)?;
        }
        Ok(())
    }

    fn parse_element_section(
        &mut self,
        out: &mut enc::ElementSection,
        section: p::ElementSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        for segment in section {
            let element = segment?;
            let (p::ElementKind::Declared, p::ElementItems::Functions(items)) =
                (element.kind, element.items)
            else {
                return Err(Error::UserError("Unexpected Runtime element segment"));
            };
            let mut kept = Vec::new();
            for item in items {
                if let Some(index) = self.indices[item? as usize] {
                    kept.push(index)
                }
            }
            out.declared(enc::Elements::Functions(kept.into()));
        }
        Ok(())
    }

    fn parse_code_section(
        &mut self,
        out: &mut enc::CodeSection,
        section: p::CodeSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        for (idx, body) in section.into_iter().enumerate() {
            let body = body?;
            if self.indices[idx].is_some() {
                self.parse_function_body(out, body)?;
            }
        }
        Ok(())
    }
}
