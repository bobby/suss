//! The compiler pipeline: source forms -> HIR -> verified explicit IR ->
//! shared-ABI fragments, plus the shipped core bootstrap (`bootstrap`) and
//! component assembly (`aot`, `command`). Native sessions, expression bundles
//! and AOT components all compile through it.
pub mod macros;
pub mod memory;
#[cfg(suss_host)]
pub mod session;
#[cfg(suss_host)]
pub mod expansion;
mod emit;
mod function_names;
pub mod analysis_record;
pub mod analyzer_edn;
pub mod hir;
pub mod ir;
pub mod primitive;
pub mod modules;
pub mod resolve;
pub mod persistent;
pub(crate) mod source;
pub mod stdlib;
mod origin;
pub mod syntax_quote;
pub mod bootstrap;
pub mod artifact_cache;
pub mod artifact_identity;
pub mod core_bindings;
pub mod compiler_facts;
pub mod compiler_names;
pub mod aot;
mod initialization;
pub mod command;
pub mod wasi;
pub use origin::{SourceOrigin, SourcePosition};
pub(crate) use origin::clone_form_metered;
use std::ops::Range;
use suss_reader::forms::resolve_conditionals;

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message} at bytes {span:?}")]
pub struct Diagnostic {
    pub span: Range<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisContext {
    Statement,
    Expression,
    Return,
}
impl AnalysisContext {
    /// Body contexts produce a return expression without granting recur scope.
    pub(crate) fn returning(self) -> Self {
        if self == Self::Expression { Self::Return } else { self }
    }
}

/// Files that an input ran, and the one it is running.
#[doc(hidden)]
#[derive(Default)]
pub struct ModuleProgress {
    pub(crate) finished: std::collections::BTreeSet<String>,
    pub(crate) running: Option<String>,
}
/// How far an input got before it failed.
#[doc(hidden)]
#[derive(Default)]
pub struct FailedInput {
    /// The names it did not define.
    pub(crate) kept: Vec<(String, String)>,
    /// The namespaces whose files it ran, or began to run.
    pub(crate) modules: ModuleProgress,
}

/// Expansion executes in a host's isolated compiled session, not the compiler.
pub struct ExpansionContext<'a> {
    pub environment: &'a resolve::Environment,
    /// Immutable namespace at entry to the enclosing top-level source form.
    /// Resolution uses the live environment above, including provisional defs.
    pub namespace_snapshot: &'a std::sync::Arc<hir::SourceNamespace>,
    pub origin: Option<&'a SourceOrigin>,
    pub phase: resolve::Phase,
    pub context: AnalysisContext,
    pub locals: &'a std::collections::HashMap<String, hir::LocalBinding>,
    pub fields: &'a std::collections::HashMap<String, hir::FieldBinding>,
    pub function_scopes: &'a [std::sync::Arc<hir::FunctionScope>],
    /// The form is evaluated by itself at the top level: a form of the source,
    /// of a `do` there, or of what a macro call there expands to.
    pub top_level: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroReload {
    Once,
    Reload,
    ReloadAll,
}
pub const DEFAULT_OPERATION_FUEL: u64 = 10_000_000;
/// The default compilation limit of source files and builds. It stops a macro
/// that never returns after about a second, and leaves room for large files.
pub const DEFAULT_COMPILE_FUEL: u64 = 1_000_000_000;
pub trait ExpansionHost {
    /// An explicit macroexpand call can defer a transformer throw to the
    /// call site. Diagnostics, cancellation and fuel failures still abort
    /// compilation. Ordinary source analysis supplies no handler.
    fn expand_with_handler(
        &mut self, form: &suss_reader::forms::Form, context: ExpansionContext<'_>,
        _on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<suss_reader::forms::Form>, Diagnostic> {
        self.expand(form, context)
    }

    /// Native Compiler.eval interns a real Var when analyzing a def, before
    /// its initializer is compiled or executed. Portable source hosts have no
    /// caller Store to mutate and retain their ordinary publication boundary.
    #[doc(hidden)]
    fn intern_native_var(&mut self, _owner: u64, _global: &resolve::Global,
        _declaration: &suss_reader::forms::Form, _doc: Option<&[u16]>) -> Result<(), Diagnostic> { Ok(()) }
    /// Materialize an actual committed source-transformer Var in a native
    /// caller. Portable hosts supply no native binding authority.
    #[doc(hidden)]
    fn intern_source_macro_var(&mut self, _owner: u64, _global: &resolve::Global,
        _span: Range<usize>) -> Result<Option<u64>, Diagnostic> { Ok(None) }
    /// Incorporate declarations actually executed by a native transformer.
    /// Ordinary isolated source hosts leave the enclosing phase unchanged.
    #[doc(hidden)]
    fn refresh_native_environment(&mut self, _environment: &mut resolve::Environment, _span: Range<usize>) -> Result<(), Diagnostic> { Ok(()) }
    /// Native composition may retain the same persistent host after preparation.
    /// Portable analysis never inspects or serializes this application context.
    #[doc(hidden)]
    fn persistent_macro_context(&self) -> Option<&(dyn std::any::Any + Send + Sync)> { None }

    /// Cumulative native work allowance for one preparation request. Compiled
    /// hosts return their configured Session allowance and debit guest/host work
    /// from that Session as well. The compiler enforces this fallback even when
    /// a custom host leaves its accounting hooks at their defaults.
    fn expansion_work_fuel(&self) -> u64 { DEFAULT_OPERATION_FUEL }
    /// One preparation request shares its expansion budget across transformer
    /// calls, recursive re-expansion and nested macro dependency preparation.
    fn begin_expansion_request(&mut self, _span: Range<usize>) -> Result<(), Diagnostic> {
        Ok(())
    }
    fn end_expansion_request(&mut self) {}

    /// Charge native analysis performed within the current expansion request.
    /// Hosts executing compiled transformers share this with their guest fuel.
    fn charge_expansion_work(&mut self, _work: u64, _span: Range<usize>) -> Result<(), Diagnostic> {
        Ok(())
    }

    /// Immutable selected macro source identities; None means unverified/unknown.
    fn artifact_dependencies(&self) -> Option<Vec<(String, String)>> { None }

    /// Analysis and macro execution have already happened. Hosts may reuse only
    /// emission bytes; staged catalogs and cells always come from this analysis.
    fn emit_fragment(
        &mut self, function: &ir::Function, phase: resolve::Phase,
        forms: &[suss_reader::forms::Form], origin: Option<&SourceOrigin>,
    ) -> Result<Vec<u8>, Diagnostic> {
        let _ = (phase, forms);
        let mut remaining = self.expansion_work_fuel();
        compile_ir_metered(function, origin.filter(|origin| origin.is_traced()), &mut |work| {
            self.charge_expansion_work(work, function.span.clone())?;
            remaining = remaining.checked_sub(work).ok_or_else(|| Diagnostic {
                span: function.span.clone(), message: "IR verification fuel exhausted".into(),
            })?;
            Ok(())
        })
    }

    fn supports_macro_imports(&self) -> bool {
        false
    }
    fn source_paths(&mut self, _paths: &[std::path::PathBuf]) {}
    /// Staged source declarations may outlive individual transformer calls.
    /// Hosts without source declarations have no state to journal.
    fn begin_declarations(&mut self) -> Result<(), Diagnostic> { Ok(()) }
    fn end_declarations(&mut self, _commit: bool) -> Result<(), Diagnostic> { Ok(()) }
    fn begin_source_module(&mut self, _origin: &SourceOrigin) -> Result<(), Diagnostic> { Ok(()) }
    /// The source module came to this `ns` form. Its later macros use what it imports.
    fn declare_source_namespace(&mut self, _declaration: &suss_reader::forms::Form) -> Result<(), Diagnostic> { Ok(()) }
    fn end_source_module(&mut self) -> Result<(), Diagnostic> { Ok(()) }
    /// A top-level Runtime form of `namespace` was analyzed. Its macros can use
    /// what it defined. A form with a `call` is not the one at its place in the
    /// source: it is a part of what the call there expands to.
    #[doc(hidden)]
    fn defined(&mut self, _form: &suss_reader::forms::Form, _defined: &[resolve::Global],
        _namespace: &str, _origin: &SourceOrigin, _call: Option<Range<usize>>) -> Result<(), Diagnostic> { Ok(()) }
    /// A macro call at the top level of `namespace` was expanded.
    #[doc(hidden)]
    fn expanded(&mut self, _form: &suss_reader::forms::Form, _expanded: Option<&suss_reader::forms::Form>, _namespace: &str) {}
    /// Whether macros use a definition that changed since they last ran.
    #[doc(hidden)]
    fn helpers_changed(&self) -> bool { false }
    /// The last definition that macros know of.
    #[doc(hidden)]
    fn helper_revision(&self) -> u64 { 0 }
    /// What inputs after `revision` give a value, and whether it is a multimethod.
    #[doc(hidden)]
    fn redefined(&self, _revision: u64) -> Vec<((String, String), bool)> { vec![] }
    /// An input finished, or failed.
    #[doc(hidden)]
    fn settle_helpers(&mut self, _revision: u64, _failed: Option<&FailedInput>) {}
    /// Why a method that the macro `target` could need is missing.
    #[doc(hidden)]
    fn missing_extension(&mut self, _target: &(String, String), _runtime: &resolve::Environment) -> Option<String> { None }
    /// Bring what the macro `target` uses up to date before it runs.
    #[doc(hidden)]
    fn update_helpers(&mut self, _target: &(String, String), _runtime: &resolve::Environment,
        _span: Range<usize>) -> Result<(), Diagnostic> { Ok(()) }
    fn declared_macro_exports(&self, _namespace: &str) -> Option<Vec<String>> { None }
    /// The native Store holding the actual transformer root, if known. This
    /// is compiler authority, never a serialized GC reference or source token.
    #[doc(hidden)]
    fn macro_binding_owner(&self, _namespace: &str, _name: &str) -> Option<u64> { None }
    fn private_macro(&self, _namespace: &str, _name: &str) -> Result<bool, Diagnostic> { Ok(false) }
    fn load_macro_namespace(
        &mut self,
        _namespace: &str,
        span: Range<usize>,
    ) -> Result<Vec<String>, Diagnostic> {
        Err(Diagnostic { span, message: "Source macro imports require an isolated compiled macro session, not yet integrated".into() })
    }

    /// While active, the first import of each macro namespace reads its source
    /// again. A dependency reload uses this so callers see changed macros.
    fn refresh_macros(&mut self, _active: bool) {}

    fn load_macro_namespace_with_policy(
        &mut self,
        namespace: &str,
        policy: MacroReload,
        span: Range<usize>,
    ) -> Result<Vec<String>, Diagnostic> {
        if policy == MacroReload::Once {
            self.load_macro_namespace(namespace, span)
        } else {
            Err(Diagnostic {
                span,
                message: "Source macro reload requires a compiled phase loading host".into(),
            })
        }
    }
    fn expand(
        &mut self,
        form: &suss_reader::forms::Form,
        context: ExpansionContext<'_>,
    ) -> Result<Option<suss_reader::forms::Form>, Diagnostic>;
}
pub(crate) struct NoExpansion;
impl ExpansionHost for NoExpansion {
    fn artifact_dependencies(&self) -> Option<Vec<(String, String)>> { Some(vec![]) }

    fn expand(
        &mut self,
        _: &suss_reader::forms::Form,
        _: ExpansionContext<'_>,
    ) -> Result<Option<suss_reader::forms::Form>, Diagnostic> {
        Ok(None)
    }
}
pub fn analyze(source: &str) -> Result<hir::Hir, Diagnostic> {
    analyze_in(
        source,
        &resolve::Environment::default(),
        resolve::Phase::Runtime,
    )
}

pub fn analyze_in(
    source: &str,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<hir::Hir, Diagnostic> {
    let _memory = memory::operation()?;
    let forms = memory::read_forms(source, None)
        .and_then(resolve_conditionals)
        .map_err(|error| Diagnostic {
            span: error.span,
            message: error.message,
        })?;
    Ok(analyze_selected_fragment(forms, 0..source.len(), environment, phase,
        &mut NoExpansion, Some(&SourceOrigin::new(source, None)))?.hir)
}
pub fn compile(source: &str) -> Result<Vec<u8>, Diagnostic> {
    compile_in(
        source,
        &resolve::Environment::default(),
        resolve::Phase::Runtime,
    )
}

pub fn compile_in(
    source: &str,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<Vec<u8>, Diagnostic> {
    let hir = analyze_in(source, environment, phase)?;
    let ir = ir::lower(&hir)?;
    let wasm = compile_ir(&ir)?;
    artifact_identity::annotate_source(&wasm, phase, Some(&SourceOrigin::new(source, None)), Some(&[]))
        .map_err(|message| Diagnostic { span: 0..source.len(), message })
}

/// Emit a normalized function only after graph/type verification and Wasm validation.
pub fn compile_ir(function: &ir::Function) -> Result<Vec<u8>, Diagnostic> {
    let wasm = emit::emit(function)?;
    artifact_identity::annotate_ir(&wasm).map_err(|message| Diagnostic { span: function.span.clone(), message })
}

pub(crate) fn compile_ir_metered(
    function: &ir::Function,
    trace: Option<&SourceOrigin>,
    meter: &mut dyn FnMut(u64) -> Result<(), Diagnostic>,
) -> Result<Vec<u8>, Diagnostic> {
    ir::verify_metered(function, meter)?;
    compile_verified_ir(function, trace)
}
/// `trace` is the source whose lines the functions keep for error reports.
pub(crate) fn compile_verified_ir(function: &ir::Function, trace: Option<&SourceOrigin>) -> Result<Vec<u8>, Diagnostic> {
    let wasm = emit::emit_verified(function, trace)?;
    artifact_identity::annotate_ir(&wasm).map_err(|message| Diagnostic { span: function.span.clone(), message })
}

/// A validated fragment and staged compiler state. Install cells in one shared
/// runtime before execution; reuse existing cells by Global identity. A compiler
/// error never changes the supplied Environment. This does not load source files.
/// AOT source artifacts may require their assembler's shared load scope; that
/// requirement is sealed into the Wasm, not retained in the reusable catalog.
#[derive(Clone)]
pub struct PreparedFragment {
    pub(crate) pending: Option<aot::link::Unit>,
    pub wasm: Vec<u8>,
    pub environment: resolve::Environment,
    pub cells: Vec<resolve::Global>,
    pub namespace_directive: Option<suss_reader::forms::Form>,
    /// The var a REPL displays as `#'ns/name`: the input's value is a `def`'s.
    pub definition: Option<hir::ResultDefinition>,
    /// Top-level forms still to prepare: a nested change of namespace and what
    /// follows it. Only a caller with a continued origin gets any.
    pub(crate) rest: Vec<suss_reader::forms::Form>,
}
pub fn prepare_fragment(
    source: &str,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<PreparedFragment, Diagnostic> {
    let _memory = memory::operation()?;
    let forms = memory::read_forms(source, None).map_err(|error| Diagnostic {
        span: error.span,
        message: error.message,
    })?;
    prepare_fragment_forms_with_origin(forms, 0..source.len(), environment, phase, &mut NoExpansion, Some(&SourceOrigin::new(source, None)))
}
/// Compile compiler-authored source with access to built-in type internals.
pub(crate) fn prepare_privileged_fragment(
    source: &str,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<PreparedFragment, Diagnostic> {
    let _memory = memory::operation()?;
    let forms = memory::read_forms(source, None).map_err(|error| Diagnostic {
        span: error.span,
        message: error.message,
    })?;
    prepare_fragment_forms_with_origin(forms, 0..source.len(), environment, phase, &mut NoExpansion, Some(&SourceOrigin::privileged(source)))
}
/// Compile owned reader/expanded forms without printing or rereading them.
/// Conditional selection and namespace preparation preserve original form spans
/// and metadata. The caller supplies the enclosing source/call-site span.
pub fn prepare_fragment_forms(
    forms: Vec<suss_reader::forms::Form>,
    span: Range<usize>,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<PreparedFragment, Diagnostic> {
    let forms = resolve_conditionals(forms).map_err(|error| Diagnostic {
        span: error.span,
        message: error.message,
    })?;
    prepare_selected_fragment(forms, span, environment, phase)
}
pub(crate) fn prepare_selected_fragment(
    forms: Vec<suss_reader::forms::Form>,
    span: Range<usize>,
    environment: &resolve::Environment,
    phase: resolve::Phase,
) -> Result<PreparedFragment, Diagnostic> {
    prepare_selected_fragment_with_expander(forms, span, environment, phase, &mut NoExpansion)
}
pub fn prepare_fragment_forms_with_expander(
    forms: Vec<suss_reader::forms::Form>,
    span: Range<usize>,
    environment: &resolve::Environment,
    phase: resolve::Phase,
    expander: &mut dyn ExpansionHost,
) -> Result<PreparedFragment, Diagnostic> {
    prepare_fragment_forms_with_origin(forms, span, environment, phase, expander, None)
}
/// Compile forms with the exact source they refer to; no printing or rereading.
/// None explicitly means no origin is available for these forms.
pub fn prepare_fragment_forms_with_origin(
    forms: Vec<suss_reader::forms::Form>, span: Range<usize>,
    environment: &resolve::Environment, phase: resolve::Phase,
    expander: &mut dyn ExpansionHost, origin: Option<&SourceOrigin>,
) -> Result<PreparedFragment, Diagnostic> {
    let mut request = ExpansionRequest::new(expander, span.clone())?;
    let forms = suss_reader::forms::resolve_conditionals_metered(forms, &mut |work| {
        request.charge_expansion_work(work, span.clone()).map_err(|error| suss_reader::ParseError {
            message: error.message, span: error.span, expected: vec![],
        })
    }).map_err(|error| Diagnostic { span: error.span, message: error.message })?;
    prepare_selected_fragment_with_origin(forms, span, environment, phase, &mut request, origin)
}
pub(crate) fn prepare_selected_fragment_with_expander(
    forms: Vec<suss_reader::forms::Form>, span: Range<usize>,
    environment: &resolve::Environment, phase: resolve::Phase,
    expander: &mut dyn ExpansionHost,
) -> Result<PreparedFragment, Diagnostic> {
    prepare_selected_fragment_with_origin(forms, span, environment, phase, expander, None)
}
pub(crate) fn prepare_selected_fragment_with_origin(
    forms: Vec<suss_reader::forms::Form>, span: Range<usize>,
    environment: &resolve::Environment, phase: resolve::Phase,
    expander: &mut dyn ExpansionHost, origin: Option<&SourceOrigin>,
) -> Result<PreparedFragment, Diagnostic> {
    let mut request = ExpansionRequest::new(expander, span.clone())?;
    request.charge_expansion_work(
        u64::try_from(forms.len()).unwrap_or(u64::MAX),
        span.clone(),
    )?;
    let mut analysis_forms = Vec::with_capacity(forms.len());
    let reported = origin.filter(|origin| environment.report_load && phase == resolve::Phase::Runtime && !origin.is_privileged());
    let place = reported.map(|origin| origin.artifact_file().unwrap_or("input"));
    for form in &forms {
        if let Some(note) = reported.zip(place).and_then(|(origin, place)| load_note(form, origin, place)) { analysis_forms.push(note); }
        analysis_forms.push(clone_form_metered(form, &mut |work| {
            request.charge_expansion_work(work, span.clone())
        })?);
    }
    let analyzed = analyze_selected_fragment(
        analysis_forms,
        span.clone(),
        environment,
        phase,
        &mut request,
        origin,
    )?;
    let function = ir::lower_metered(&analyzed.hir, &mut |work| {
        request.charge_expansion_work(work, analyzed.hir.span.clone())
    })?;
    let load = analyzed.environment.aot_load;
    let (wasm, pending) = if phase == resolve::Phase::Runtime && load == Some(aot::link::Emission::Deferred) {
        let dependencies = request.artifact_dependencies();
        let key = artifact_cache::ArtifactCache::prepare_key(
            &function, phase, &forms, origin, dependencies.as_deref(),
            &mut |work| request.host.charge_expansion_work(work, function.span.clone()),
        )?;
        (Vec::new(), Some(aot::link::Unit {
            forms, hir: analyzed.hir.clone(), function, origin: origin.cloned(), dependencies,
            key, remaining: std::sync::Arc::new(request.link_fuel().into()),
            slots: analyzed.environment.slot_names_since(Some(environment)),
        }))
    } else {
        let traced = origin.filter(|origin| phase == resolve::Phase::Runtime && load.is_none() && !origin.is_privileged())
            .map(SourceOrigin::traced);
        let wasm = request.emit_fragment(&function, phase, &forms, traced.as_ref().or(origin))?;
        let wasm = if load.is_some() { initialization::mark(wasm) } else { wasm };
        let dependencies = request.artifact_dependencies();
        let wasm = artifact_identity::annotate_source(&wasm, phase, origin, dependencies.as_deref())
            .map_err(|message| Diagnostic { span: function.span.clone(), message })?;
        memory::charge(memory::Stage::Artifacts, wasm.len(), function.span.clone())?;
        (wasm, None)
    };
    let mut environment = analyzed.environment;
    environment.native_evaluation_namespace = false;
    environment.clear_native_macro_status();
    Ok(PreparedFragment { wasm, pending, environment,
        cells: analyzed.cells, namespace_directive: analyzed.namespace_directive,
        definition: hir::result_definition(&analyzed.hir), rest: analyzed.rest })
}

/// `(suss.core/--loading "file:line")`, to run before a form that may throw.
fn load_note(form: &suss_reader::forms::Form, origin: &SourceOrigin, file: &str) -> Option<suss_reader::forms::Form> {
    use suss_reader::forms::{Form, Kind};
    let Kind::List(items) = &form.kind else { return None };
    // A namespace change has to stay the first form.
    if source::starts_input(form) { return None; }
    if let Some(Kind::Symbol(head)) = items.first().map(|item| &item.kind) {
        match head.name.as_str() {
            "ns" | "declare" | "comment" | "defn" | "defn-" | "defmacro" | "deftype" | "defrecord" | "defprotocol" => return None,
            "def" if !matches!(items.last().map(|item| &item.kind), Some(Kind::List(_))) => return None,
            _ => {}
        }
    }
    let line = origin.position(form.span.start)?.line;
    let place = format!("{file}:{line}");
    let node = |kind| Form { kind, span: form.span.clone(), metadata: Vec::new() };
    Some(node(Kind::List(vec![
        node(Kind::Symbol(suss_reader::Symbol::namespaced("suss.core", "--loading"))),
        node(Kind::String(place.encode_utf16().collect())),
    ])))
}

pub(crate) struct AnalyzedFragment {
    pub hir: hir::Hir,
    pub environment: resolve::Environment,
    pub cells: Vec<resolve::Global>,
    pub namespace_directive: Option<suss_reader::forms::Form>,
    pub rest: Vec<suss_reader::forms::Form>,
}
pub(crate) struct ExpansionRequest<'a> {
    _memory: memory::Scope,
    host: &'a mut dyn ExpansionHost,
    remaining: u64,
}
impl<'a> ExpansionRequest<'a> {
    fn link_fuel(&self) -> u64 {
        self.remaining.min(self.host.expansion_work_fuel())
    }

    pub(crate) fn new(host: &'a mut dyn ExpansionHost, span: Range<usize>) -> Result<Self, Diagnostic> {
        let _memory = memory::operation()?;
        host.begin_expansion_request(span)?;
        let remaining = host.expansion_work_fuel();
        Ok(Self { host, remaining, _memory })
    }
}
impl ExpansionHost for ExpansionRequest<'_> {
    fn intern_native_var(&mut self, owner: u64, global: &resolve::Global,
        declaration: &suss_reader::forms::Form, doc: Option<&[u16]>) -> Result<(), Diagnostic> {
        self.host.intern_native_var(owner, global, declaration, doc)
    }
    fn intern_source_macro_var(&mut self, owner: u64, global: &resolve::Global,
        span: Range<usize>) -> Result<Option<u64>, Diagnostic> {
        self.host.intern_source_macro_var(owner, global, span)
    }
    fn refresh_native_environment(&mut self, environment: &mut resolve::Environment, span: Range<usize>) -> Result<(), Diagnostic> {
        self.host.refresh_native_environment(environment, span)
    }
    fn persistent_macro_context(&self) -> Option<&(dyn std::any::Any + Send + Sync)> {
        self.host.persistent_macro_context()
    }

    fn expansion_work_fuel(&self) -> u64 { self.remaining }
    fn charge_expansion_work(&mut self, work: u64, span: Range<usize>) -> Result<(), Diagnostic> {
        self.host.charge_expansion_work(work, span.clone())?;
        self.remaining = self.remaining.checked_sub(work).ok_or_else(|| Diagnostic {
            span,
            message: "Macro expansion native work fuel exhausted".into(),
        })?;
        Ok(())
    }
    fn emit_fragment(
        &mut self, function: &ir::Function, phase: resolve::Phase,
        forms: &[suss_reader::forms::Form], origin: Option<&SourceOrigin>,
    ) -> Result<Vec<u8>, Diagnostic> {
        self.host.emit_fragment(function, phase, forms, origin)
    }
    fn artifact_dependencies(&self) -> Option<Vec<(String, String)>> {
        self.host.artifact_dependencies()
    }
    fn supports_macro_imports(&self) -> bool { self.host.supports_macro_imports() }
    fn source_paths(&mut self, paths: &[std::path::PathBuf]) { self.host.source_paths(paths) }
    fn begin_declarations(&mut self) -> Result<(), Diagnostic> { self.host.begin_declarations() }
    fn end_declarations(&mut self, commit: bool) -> Result<(), Diagnostic> { self.host.end_declarations(commit) }
    fn begin_source_module(&mut self, origin: &SourceOrigin) -> Result<(), Diagnostic> { self.host.begin_source_module(origin) }
    fn declare_source_namespace(&mut self, declaration: &suss_reader::forms::Form) -> Result<(), Diagnostic> {
        self.host.declare_source_namespace(declaration)
    }
    fn end_source_module(&mut self) -> Result<(), Diagnostic> { self.host.end_source_module() }
    fn defined(&mut self, form: &suss_reader::forms::Form, defined: &[resolve::Global],
        namespace: &str, origin: &SourceOrigin, call: Option<Range<usize>>) -> Result<(), Diagnostic> {
        self.host.defined(form, defined, namespace, origin, call)
    }
    fn declared_macro_exports(&self, namespace: &str) -> Option<Vec<String>> { self.host.declared_macro_exports(namespace) }
    fn macro_binding_owner(&self, namespace: &str, name: &str) -> Option<u64> { self.host.macro_binding_owner(namespace, name) }
    fn private_macro(&self, namespace: &str, name: &str) -> Result<bool, Diagnostic> { self.host.private_macro(namespace, name) }
    fn load_macro_namespace(&mut self, namespace: &str, span: Range<usize>) -> Result<Vec<String>, Diagnostic> {
        self.host.load_macro_namespace(namespace, span)
    }
    fn load_macro_namespace_with_policy(&mut self, namespace: &str, policy: MacroReload, span: Range<usize>) -> Result<Vec<String>, Diagnostic> {
        self.host.load_macro_namespace_with_policy(namespace, policy, span)
    }
    fn expand(&mut self, form: &suss_reader::forms::Form, context: ExpansionContext<'_>) -> Result<Option<suss_reader::forms::Form>, Diagnostic> {
        self.host.expand(form, context)
    }
    fn expand_with_handler(
        &mut self, form: &suss_reader::forms::Form, context: ExpansionContext<'_>,
        on_throw: Option<&mut dyn FnMut(String)>,
    ) -> Result<Option<suss_reader::forms::Form>, Diagnostic> {
        self.host.expand_with_handler(form, context, on_throw)
    }
}
impl Drop for ExpansionRequest<'_> {
    fn drop(&mut self) {
        self.host.end_expansion_request();
    }
}
pub(crate) fn analyze_selected_fragment(
    mut forms: Vec<suss_reader::forms::Form>, span: Range<usize>,
    environment: &resolve::Environment, phase: resolve::Phase,
    expander: &mut dyn ExpansionHost, origin: Option<&SourceOrigin>,
) -> Result<AnalyzedFragment, Diagnostic> {
    let mut request = ExpansionRequest::new(expander, span.clone())?;
    let mut snapshot = environment.clone();
    let namespace_directive = source::namespace(&mut forms, &mut snapshot, phase, &mut request)?;
    source::resolve_auto_keywords(&mut forms, &snapshot, phase)?;
    analysis_record::clear_pending();
    let mut rest = Vec::new();
    let (hir, environment) = hir::prepare_with_origin(&forms, span, environment, &snapshot, phase, &mut request, origin, &mut rest)?;
    analysis_record::fragment(phase, origin, namespace_directive.as_ref(), &environment);
    let cells = environment
        .cells()
        .into_iter()
        .filter(|cell| cell.phase() == phase)
        .collect();
    Ok(AnalyzedFragment {
        hir, environment, cells, namespace_directive, rest,
    })
}
