//! wasm-merge resolves direct links but repeats each fragment's imports
//! from the shared Runtime and binding instances. A component forbids
//! duplicate module/field pairs. Coalesce only identical imports, shifting
//! defined indices past the shorter prefix in each independent space.
use super::*;
use wasm_encoder::reencode::{Error, Reencode};

#[derive(Default)]
struct Indices {
    imports: Vec<u32>,
    retained: u32,
}

impl Indices {
    fn index(&self, old: u32) -> u32 {
        self.imports
            .get(old as usize)
            .copied()
            .unwrap_or_else(|| old - self.imports.len() as u32 + self.retained)
    }
}

#[derive(Default)]
struct Link {
    functions: Indices,
    globals: Indices,
    tags: Indices,
}

impl Reencode for Link {
    type Error = &'static str;

    fn parse_import_section(
        &mut self,
        out: &mut wasm_encoder::ImportSection,
        section: wasmparser::ImportSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        let mut seen = BTreeMap::new();
        for item in section.into_imports() {
            let item = item?;
            let ty = self.entity_type(item.ty)?;
            let space = match item.ty {
                TypeRef::Func(_) => &mut self.functions,
                TypeRef::Global(_) => &mut self.globals,
                TypeRef::Tag(_) => &mut self.tags,
                _ => return Err(Error::UserError("Unsupported application import kind")),
            };
            let key = (item.module, item.name);
            let index = if let Some(&(previous, index)) = seen.get(&key) {
                if previous != item.ty {
                    return Err(Error::UserError("Conflicting application import types"));
                }
                index
            } else {
                let index = space.retained;
                space.retained += 1;
                seen.insert(key, (item.ty, index));
                out.import(item.module, item.name, ty);
                index
            };
            space.imports.push(index);
        }
        Ok(())
    }

    fn function_index(&mut self, old: u32) -> Result<u32, Error<Self::Error>> {
        Ok(self.functions.index(old))
    }

    fn global_index(&mut self, old: u32) -> Result<u32, Error<Self::Error>> {
        Ok(self.globals.index(old))
    }

    fn tag_index(&mut self, old: u32) -> Result<u32, Error<Self::Error>> {
        Ok(self.tags.index(old))
    }
}

pub(super) fn coalesce(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut module = wasm_encoder::Module::new();
    Link::default()
        .parse_core_module(&mut module, Parser::new(0), bytes)
        .map_err(|e| format!("Linking browser imports: {e}"))?;
    Ok(module.finish())
}

#[cfg(all(test, not(suss_generator)))]
mod tests {
    use super::*;

    #[test]
    fn remap_uses_and_definitions_in_each_index_space() {
        let input = wat::parse_str(
            r#"(module
            (import "r" "f" (func))
            (import "r" "g" (global i32))
            (import "r" "e" (tag))
            (import "r" "f" (func))
            (import "r" "g" (global i32))
            (import "r" "e" (tag))
            (global i32 (global.get 1))
            (func (export "eval") (call 1) (drop (global.get 2)) (throw 1))
            (elem declare func 2))"#,
        )
        .unwrap();
        let bytes = coalesce(&input).unwrap();
        let api = interface(&mut Validator::new(), &bytes).unwrap();
        assert_eq!(api.imports.len(), 3);
        assert!(api.imports.values().all(|items| items.len() == 1));
        assert!(api.exports.contains_key("eval"));
    }

    #[test]
    fn reject_same_name_with_a_different_type_or_kind() {
        for other in ["(global (mut i32))", "(func)"] {
            let input = wat::parse_str(format!(
                r#"(module (import "r" "g" (global i32)) (import "r" "g" {other}))"#
            ))
            .unwrap();
            assert!(
                coalesce(&input)
                    .unwrap_err()
                    .contains("Conflicting application import")
            );
        }
    }
}
