//! Ordered AOT loading under one dynamic namespace binding (#312).
//! Original Suss code. Incremental sessions keep their independent frames.
use super::{Diagnostic, PreparedFragment, resolve::Phase};
use crate::runtime_abi;
use std::borrow::Cow;
use suss_reader::Symbol;
use wasm_encoder::*;

pub(super) const MODULE: &str = "suss.load";
const SCOPE_SECTION: &str = "suss.aot-load-scope";

/// The body requires its assembler's load binding. Add before the source
/// identity is sealed, so that the execution requirement is integrity checked.
pub(super) fn mark(mut wasm: Vec<u8>) -> Vec<u8> {
    wasm.push(0);
    CustomSection {
        name: Cow::Borrowed(SCOPE_SECTION),
        data: Cow::Borrowed(&[1]),
    }
    .encode(&mut wasm);
    wasm
}

fn requires_load(wasm: &[u8]) -> Result<bool, Diagnostic> {
    let error = |message| Diagnostic {
        span: 0..0,
        message,
    };
    let mut marked = false;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let payload =
            payload.map_err(|failure| error(format!("Invalid AOT load artifact: {failure}")))?;
        if let wasmparser::Payload::CustomSection(section) = payload
            && section.name() == SCOPE_SECTION
        {
            if marked || section.data() != [1] {
                return Err(error(
                    "Invalid or duplicate AOT load scope marker".to_owned(),
                ));
            }
            marked = true;
        }
    }
    Ok(marked)
}

pub(super) struct Plan {
    pub names: Vec<String>,
    pub module: Option<Vec<u8>>,
    source_count: usize,
}

impl Plan {
    /// Schema factories run immediately after core, before user initializers.
    /// They retain their own frames and are excluded from the shared load.
    pub fn new(fragments: &[PreparedFragment], schema_count: usize) -> Result<Self, Diagnostic> {
        let source_count = fragments.len() - schema_count;
        let mut ordered = false;
        for fragment in fragments {
            ordered |= requires_load(&fragment.wasm)?;
        }
        if !ordered {
            return Ok(Self {
                names: (0..fragments.len())
                    .map(|index| format!("suss.fragment.{index}"))
                    .collect(),
                module: None,
                source_count,
            });
        }
        let namespace = fragments
            .last()
            .expect("AOT requires fragments")
            .environment
            .resolve(
                Phase::Runtime,
                &Symbol::namespaced("suss.core", "*ns*"),
                0..0,
            )?
            .global()
            .clone();
        let mut names = vec!["suss.fragment.0".to_owned(), MODULE.to_owned()];
        names.extend((source_count..fragments.len()).map(|index| format!("suss.fragment.{index}")));
        let value = ValType::Ref(RefType::EQREF);
        let mut types = runtime_abi::prelude();
        let mut imports = ImportSection::new();
        for (index, (name, params)) in [
            ("binding-get", vec![value]),
            (
                "closure-new",
                vec![
                    value,
                    runtime_abi::invoke_type(),
                    ValType::I32,
                    ValType::I32,
                ],
            ),
            ("dynamic-invoke", vec![value, value]),
        ]
        .into_iter()
        .enumerate()
        {
            types.ty().function(params, [value]);
            imports.import(
                "suss.runtime",
                name,
                EntityType::Function(runtime_abi::TYPE_COUNT + index as u32),
            );
        }
        types.ty().function([], [value]);
        for index in 1..source_count {
            imports.import(
                &format!("suss.fragment.{index}"),
                "eval",
                EntityType::Function(runtime_abi::TYPE_COUNT + 3),
            );
        }
        imports.import(
            namespace.import_module(),
            &namespace.import_name(),
            EntityType::Global(GlobalType {
                val_type: runtime_abi::binding_cell_type(),
                mutable: false,
                shared: false,
            }),
        );
        let callback = 3 + source_count as u32 - 1;
        let mut functions = FunctionSection::new();
        functions.function(runtime_abi::INVOKE);
        functions.function(runtime_abi::TYPE_COUNT + 3);
        let mut code = CodeSection::new();
        let mut body = Function::new([]);
        for index in 1..source_count {
            body.instruction(&Instruction::Call(3 + index as u32 - 1))
                .instruction(&Instruction::Drop);
        }
        body.instruction(&Instruction::RefNull(HeapType::Abstract {
            shared: false,
            ty: AbstractHeapType::Eq,
        }))
        .instruction(&Instruction::End);
        code.function(&body);
        let mut body = Function::new([(1, value)]);
        for instruction in [
            Instruction::GlobalGet(0),
            Instruction::Call(0),
            Instruction::LocalSet(0),
            Instruction::GlobalGet(0),
            Instruction::LocalGet(0),
            Instruction::LocalGet(0),
            Instruction::ArrayNewFixed {
                array_type_index: runtime_abi::ARGS,
                array_size: 3,
            },
            Instruction::RefNull(HeapType::Abstract {
                shared: false,
                ty: AbstractHeapType::Eq,
            }),
            Instruction::RefFunc(callback),
            Instruction::I32Const(0),
            Instruction::I32Const(0),
            Instruction::Call(1),
            Instruction::Call(2),
            Instruction::End,
        ] {
            body.instruction(&instruction);
        }
        code.function(&body);
        let mut exports = ExportSection::new();
        exports.export("eval", ExportKind::Func, callback + 1);
        let mut elements = ElementSection::new();
        elements.declared(Elements::Functions(Cow::Borrowed(&[callback])));
        let mut module = Module::new();
        module
            .section(&runtime_abi::Manifest::default().section())
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(&exports)
            .section(&elements)
            .section(&code);
        Ok(Self {
            names,
            module: Some(module.finish()),
            source_count,
        })
    }

    /// Only the application and its ordered load are one link unit. Keep
    /// core at index zero and schema factories after the application. The
    /// driver still invokes the same eval under the same namespace binding.
    pub fn link(
        &mut self,
        fragments: &[PreparedFragment],
        links: &mut Vec<std::collections::BTreeMap<String, usize>>,
        merge_sources: bool,
    ) -> Result<Vec<Vec<u8>>, Diagnostic> {
        if !merge_sources {
            return Ok(fragments.iter().map(|f| f.wasm.clone()).collect());
        }
        #[cfg(not(suss_host))]
        {
            let _ = links;
            Err(Diagnostic {
                span: 0..0,
                message: "--merge-sources needs the native compiler host".into(),
            })
        }
        #[cfg(suss_host)]
        {
            let load = self.module.take().ok_or_else(|| Diagnostic {
                span: 0..0,
                message: "--merge-sources requires ordered source initialization".into(),
            })?;
            let application = super::aot::optimize::browser::merge_sources(
                &fragments[..self.source_count],
                links,
                load,
            )?;
            let mut modules = vec![fragments[0].wasm.clone(), application];
            modules.extend(
                fragments[self.source_count..]
                    .iter()
                    .map(|f| f.wasm.clone()),
            );
            self.source_count = 2;
            self.names = (0..modules.len())
                .map(|i| format!("suss.fragment.{i}"))
                .collect();
            Ok(modules)
        }
    }

    pub fn arguments(
        &self,
        runtime: u32,
        bindings: u32,
        first_fragment: u32,
    ) -> Vec<(String, ModuleArg)> {
        let mut args = vec![
            ("suss.runtime".to_owned(), ModuleArg::Instance(runtime)),
            (
                "suss.bindings.runtime".to_owned(),
                ModuleArg::Instance(bindings),
            ),
        ];
        args.extend((1..self.source_count).map(|index| {
            (
                format!("suss.fragment.{index}"),
                ModuleArg::Instance(first_fragment + index as u32),
            )
        }));
        args
    }
}

#[cfg(all(test, suss_host, not(suss_generator)))]
mod tests {
    use crate::portable_session::gc::*;
    use super::*;
    use crate::portable_session::{RuntimeNumber, runtime_number};
    use wasmtime::{AsContextMut, Config, Engine, Instance, Linker, Module, Rooted, Store, Val};

    #[test]
    fn scope_marker_is_versioned_and_unique() {
        let plain = wasm_encoder::Module::new().finish();
        assert!(!requires_load(&plain).unwrap());
        let marked = mark(plain.clone());
        assert!(requires_load(&marked).unwrap());
        assert!(requires_load(&mark(marked)).is_err());
        let mut unknown = plain;
        unknown.push(0);
        CustomSection {
            name: Cow::Borrowed(SCOPE_SECTION),
            data: Cow::Borrowed(&[2]),
        }
        .encode(&mut unknown);
        assert!(requires_load(&unknown).is_err());
    }

    #[test]
    fn failed_ordered_load_restores_namespace_and_retains_only_prior_effects() {
        static ENGINE: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
        let engine = ENGINE.get_or_init(|| {
            let mut config = Config::new();
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .consume_fuel(true)
                .cranelift_opt_level(wasmtime::OptLevel::None);
            Engine::new(&config).unwrap()
        });
        let fragments = crate::portable_aot::prepare_source(
            "(ns one) (def visits 0) (def visits 1) (def ^:redef update-visits (fn [v] (def visits v))) (ns two)\n\
             (one/update-visits 2) (throw 17) (one/update-visits 3)",
            None,
            &[],
        )
        .unwrap();
        let plan = Plan::new(&fragments, 0).unwrap();
        let cells = fragments
            .iter()
            .flat_map(|fragment| fragment.cells.iter().cloned())
            .collect::<Vec<_>>();
        let bindings =
            super::super::core_bindings::compile_with_cells(Phase::Runtime, &cells).unwrap();
        let mut store = Store::new(engine, ());
        store.set_fuel(200_000_000).unwrap();
        let runtime = Instance::new(
            &mut store,
            &Module::new(engine, runtime_abi::module()).unwrap(),
            &[],
        )
        .unwrap();
        let mut linker = Linker::new(engine);
        linker
            .instance(&mut store, "suss.runtime", runtime)
            .unwrap();
        let bindings = linker
            .instantiate(&mut store, &Module::new(engine, bindings.wasm).unwrap())
            .unwrap();
        linker
            .instance(&mut store, "suss.bindings.runtime", bindings)
            .unwrap();
        let mut instances = Vec::new();
        for (index, fragment) in fragments.iter().enumerate() {
            let instance = linker
                .instantiate(&mut store, &Module::new(engine, &fragment.wasm).unwrap())
                .unwrap();
            linker
                .instance(&mut store, &format!("suss.fragment.{index}"), instance)
                .unwrap();
            instances.push(instance);
        }
        let mut result = [Val::null_any_ref()];
        instances[0]
            .get_func(&mut store, "eval")
            .unwrap()
            .call_rooted(&mut store, &[], &mut result)
            .unwrap();
        let get = runtime.get_func(&mut store, "binding-get").unwrap();
        let read = |store: &mut Store<()>, symbol: Symbol| {
            let global = fragments
                .last()
                .unwrap()
                .environment
                .resolve(Phase::Runtime, &symbol, 0..0)
                .unwrap()
                .global()
                .clone();
            let cell = bindings
                .get_global(&mut *store, &global.import_name())
                .unwrap()
                .get(&mut *store).to_rooted(&mut *store).unwrap();
            let mut result = [Val::null_any_ref()];
            get.call_rooted(store, &[cell], &mut result).unwrap();
            result[0]
        };
        let before = read(&mut store, Symbol::namespaced("suss.core", "*ns*"));
        let load = linker
            .instantiate(
                &mut store,
                &Module::new(engine, plan.module.unwrap()).unwrap(),
            )
            .unwrap();
        assert!(
            load.get_func(&mut store, "eval")
                .unwrap()
                .call_rooted(&mut store, &[], &mut result)
                .is_err()
        );
        let exception = store
            .as_context_mut()
            .take_pending_exception()
            .expect("language throw");
        let payload = exception.fields(&mut store).unwrap().collect::<Vec<_>>();
        assert_eq!(
            runtime_number(&mut store, &payload[0]).unwrap(),
            Some(RuntimeNumber::Long(17))
        );
        store.gc(None).unwrap();
        let after = read(&mut store, Symbol::namespaced("suss.core", "*ns*"));
        assert!(
            Rooted::ref_eq(
                &store,
                &before.unwrap_anyref().unwrap().unwrap_rooted(),
                &after.unwrap_anyref().unwrap().unwrap_rooted()
            )
            .unwrap()
        );
        let visits = read(&mut store, Symbol::namespaced("one", "visits"));
        assert_eq!(
            runtime_number(&mut store, &visits).unwrap(),
            Some(RuntimeNumber::Long(2))
        );
        runtime
            .get_func(&mut store, "dynamic-save")
            .unwrap()
            .call_rooted(&mut store, &[], &mut result)
            .unwrap();
        assert!(
            result[0].unwrap_anyref().is_none(),
            "load binding leaked after throw"
        );
    }
}
