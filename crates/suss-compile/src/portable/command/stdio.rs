//! Resolve the official output capability only when compiled application
//! fragments import a printer. The bootstrap contains printer definitions
//! even when the application does no I/O.
use super::{diagnostic, shape::Types};
use crate::portable::{
    Diagnostic, PreparedFragment,
    resolve::{Global, Phase},
};
use wasm_encoder::*;
use wit_parser::{Resolve, Type, TypeDefKind, WorldId, WorldItem};

/// One of the official output streams and the core function that writes to it.
pub(super) struct Output {
    pub cell: Global,
    stream: u32,
    future: u32,
}

impl Output {
    /// Standard output, when the application or a dependency can print.
    pub fn stdout(
        fragments: &[PreparedFragment],
        resolve: &Resolve,
        world: WorldId,
        types: &mut Types<'_>,
        imports: &mut ComponentImportSection,
    ) -> Result<Option<Self>, Diagnostic> {
        if !fragments[1..].iter().any(uses_output) {
            return Ok(None);
        }
        Self::import("stdout", "*print-fn*", fragments, resolve, world, types, imports)
    }

    /// Standard error, which every command with the core uses to report an
    /// uncaught exception.
    pub fn stderr(
        fragments: &[PreparedFragment],
        resolve: &Resolve,
        world: WorldId,
        types: &mut Types<'_>,
        imports: &mut ComponentImportSection,
    ) -> Result<Option<Self>, Diagnostic> {
        Self::import("stderr", "*print-err-fn*", fragments, resolve, world, types, imports)
    }

    fn import(
        stream_name: &str,
        printer: &str,
        fragments: &[PreparedFragment],
        resolve: &Resolve,
        world: WorldId,
        types: &mut Types<'_>,
        imports: &mut ComponentImportSection,
    ) -> Result<Option<Self>, Diagnostic> {
        let Some(cell) = fragments[0].cells.iter().find(|g| {
            g.phase() == Phase::Runtime && g.namespace() == "suss.core" && g.name() == printer
        }) else {
            return Ok(None);
        };
        let world = &resolve.worlds[world];
        let (name, interface) = world
            .imports
            .iter()
            .find_map(|(key, item)| {
                let WorldItem::Interface { id, .. } = item else {
                    return None;
                };
                let interface = &resolve.interfaces[*id];
                (interface.package == world.package && interface.name.as_deref() == Some(stream_name))
                    .then(|| (resolve.name_world_key(key), interface))
            })
            .ok_or_else(|| diagnostic(format!("Official {stream_name} interface missing")))?;
        let invalid = || diagnostic("Unexpected official write-via-stream signature");
        let function = interface
            .functions
            .get("write-via-stream")
            .ok_or_else(invalid)?;
        let [parameter] = function.params.as_slice() else {
            return Err(invalid());
        };
        let (Type::Id(stream), Some(Type::Id(future))) = (parameter.ty, function.result) else {
            return Err(invalid());
        };
        let TypeDefKind::Future(Some(Type::Id(result))) = resolve.types[future].kind else {
            return Err(invalid());
        };
        let TypeDefKind::Result(ref shape) = resolve.types[result].kind else {
            return Err(invalid());
        };
        let Some(Type::Id(error)) = shape.err else {
            return Err(invalid());
        };
        // The interface imports error-code from wasi:cli/types.
        // Keep that interface alias when encoding the signature, and follow
        // it to the enum for the canonical discriminant size check.
        let mut definition = error;
        while let TypeDefKind::Type(Type::Id(next)) = resolve.types[definition].kind {
            definition = next;
        }
        if !matches!(
            resolve.types[stream].kind,
            TypeDefKind::Stream(Some(Type::U8))
        ) || shape.ok.is_some()
            || !matches!(&resolve.types[definition].kind, TypeDefKind::Enum(e) if e.cases.len() <= 256)
        {
            return Err(invalid());
        }
        let mut local = Types::new_instance(resolve);
        local.export_named("error-code", error)?;
        let write = local.function(function)?;
        local
            .section
            .export(function.name.as_str(), ComponentTypeRef::Func(write));
        let index = types.len();
        types.section.instance(&local.section);
        imports.import(&name, ComponentTypeRef::Instance(index));
        Ok(Some(Self {
            cell: cell.clone(),
            stream: types.named(stream)?,
            future: types.named(future)?,
        }))
    }

    pub fn lower(&self, section: &mut CanonicalFunctionSection, send: u32) {
        section
            .stream_new(self.stream)
            .lower(send, [])
            .stream_write(self.stream, [CanonicalOption::Memory(0)])
            .stream_drop_writable(self.stream)
            .future_read(self.future, [CanonicalOption::Memory(0)])
            .future_drop_readable(self.future);
    }
}

pub(super) const FUNCTIONS: [&str; 6] = [
    "stdout-new",
    "stdout-send",
    "stdout-write",
    "stdout-close",
    "stdout-result",
    "stdout-drop",
];

fn uses_output(fragment: &PreparedFragment) -> bool {
    for item in wasmparser::Parser::new(0).parse_all(&fragment.wasm) {
        if let Ok(wasmparser::Payload::ImportSection(imports)) = item {
            return imports.into_imports().flatten().any(|i| {
                i.module == "suss.bindings.runtime"
                    && matches!(
                        i.name.strip_prefix("suss.core/"),
                        Some(
                            "pr" | "prn"
                                | "print"
                                | "println"
                                | "flush"
                                | "newline"
                                | "*out*"
                                | "*print-fn*"
                        )
                    )
            });
        }
    }
    false
}
