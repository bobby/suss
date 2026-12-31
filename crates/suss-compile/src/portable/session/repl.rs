//! Value display for the compiled native REPL, without evaluating source again.
use crate::portable_session::gc::*;
use crate::portable_session::{Session, SessionHost, SessionError, SessionValue};
use wasmtime::Val;

enum Output {
    Literal(&'static str),
    Text(String),
    Number,
    Printed,
}

/// Own the session's `pr-str` for one native session; discard on reset.
#[derive(Default)]
pub struct NativeDisplay {
    printer: Option<SessionValue>,
}
impl NativeDisplay {
    pub fn clear(&mut self) {
        self.printer = None;
    }
    /// Display a value as the guest's `pr-str` prints it (#288). Futures and
    /// streams keep their nominal text, so printing never awaits one; a
    /// session without core displays only strings, numbers and literals.
    pub fn display(
        &mut self,
        session: &mut SessionHost<'_>,
        value: &SessionValue,
    ) -> Result<String, SessionError> {
        if let Some(leaf) = crate::portable_macro_data::display_leaf(session, value)? {
            return Ok(leaf.text().into());
        }
        let host = match inspect_display(session, value)? {
            Output::Literal(text) => return Ok(text.into()),
            host => host,
        };
        if self.printer.is_none() {
            match session.eval("suss.core/pr-str") {
                Ok(printer) => self.printer = Some(printer),
                // Without core, the host formats strings and numbers alone.
                Err(error) => {
                    return match host {
                        Output::Text(text) => Ok(text),
                        Output::Number => session.number_text(value),
                        Output::Literal(_) | Output::Printed => Err(error),
                    };
                }
            }
        }
        let printer = self.printer.as_ref().unwrap();
        let text = session.invoke(printer, &[value])?;
        string_text(session, &text)?
            .ok_or_else(|| SessionError::Host(wasmtime::Error::msg("pr-str must return a string")))
    }
}
pub fn display(session: &mut SessionHost<'_>, value: &SessionValue) -> Result<String, SessionError> {
    NativeDisplay::default().display(session, value)
}
/// A string's text, with lone surrogates escaped, or None for another value.
fn string_text(
    session: &mut SessionHost<'_>,
    value: &SessionValue,
) -> Result<Option<String>, SessionError> {
    session.inspect(value, |mut store, value| {
        let Some(array) = value
            .unwrap_anyref()
            .and_then(|reference| reference.rooted_array(&mut store).ok().flatten())
        else {
            return Ok(None);
        };
        if !matches!(array.ty(&store)?.element_type(), wasmtime::StorageType::I16) {
            return Ok(None);
        }
        if array.len(&store)? > 8_388_608 {
            return Err(wasmtime::Error::msg("Value display exceeds output bound"));
        }
        let units = array
            .elems(&mut store)?
            .map(|unit| unit.unwrap_i32() as u16)
            .collect::<Vec<_>>();
        let mut text = String::new();
        for unit in char::decode_utf16(units) {
            match unit {
                Ok(c) => text.push(c),
                Err(error) => text.push_str(&format!("\\u{:04x}", error.unpaired_surrogate())),
            }
        }
        Ok(Some(text))
    })
}
fn inspect_display(session: &mut SessionHost<'_>, value: &SessionValue) -> Result<Output, SessionError> {
    let output = session.inspect(value, |mut store, value| {
        if let Some(tag) = crate::portable_session::sentinel_tag(&mut store, &value)? {
            return Ok(Output::Literal(match tag as i32 {
                crate::runtime_abi::NIL => "nil",
                crate::runtime_abi::FALSE => "false",
                crate::runtime_abi::TRUE => "true",
                crate::runtime_abi::UNDEFINED => "#<unbound>",
                _ => return Err(wasmtime::Error::msg("Unknown language sentinel")),
            }));
        }
        if let Some(crate::portable_session::RuntimeNumber::Long(_)) =
            crate::portable_session::runtime_number(&mut store, &value)?
        {
            return Ok(Output::Number);
        }
        let reference = value
            .unwrap_anyref()
            .expect("a non-sentinel value has a reference");
        if let Some(array) = reference.rooted_array(&mut store)? {
            if !matches!(array.ty(&store)?.element_type(), wasmtime::StorageType::I16) {
                return Ok(Output::Printed);
            }
            let mut units = Vec::new();
            for unit in array.elems(&mut store)? {
                let Val::I32(unit) = unit else {
                    return Ok(Output::Printed);
                };
                units.push(unit as u16);
            }
            let mut text = String::from("\"");
            for unit in char::decode_utf16(units) {
                match unit {
                    Ok('"') => text.push_str("\\\""),
                    Ok('\\') => text.push_str("\\\\"),
                    Ok('\n') => text.push_str("\\n"),
                    Ok('\r') => text.push_str("\\r"),
                    Ok('\t') => text.push_str("\\t"),
                    Ok(c) if c.is_control() => text.push_str(&format!("\\u{:04x}", c as u32)),
                    Ok(c) => text.push(c),
                    Err(error) => text.push_str(&format!("\\u{:04x}", error.unpaired_surrogate())),
                }
            }
            text.push('"');
            return Ok(Output::Text(text));
        }
        let object = reference
            .rooted_struct(&mut store)?
            .ok_or_else(|| wasmtime::Error::msg("Unsupported language value display"))?;
        let fields = object.rooted_fields(&mut store)?;
        Ok(match fields.as_slice() {
            [Val::F64(bits)] => {
                let number = f64::from_bits(*bits);
                if number.is_nan() {
                    Output::Text("##NaN".into())
                } else if number == f64::INFINITY {
                    Output::Text("##Inf".into())
                } else if number == f64::NEG_INFINITY {
                    Output::Text("##-Inf".into())
                } else {
                    Output::Number
                }
            }
            _ => Output::Printed,
        })
    })?;
    Ok(output)
}

pub fn error_display(session: &mut SessionHost<'_>, error: &SessionError) -> String {
    match error {
        SessionError::Language(value) => match exception_text(session, value) {
            Ok(text) => match &value.thrown_at {
                Some(location) => format!("Uncaught language exception: {text}\n  at {location}"),
                None => format!("Uncaught language exception: {text}"),
            },
            Err(_) => error.to_string(),
        },
        SessionError::Compile(diagnostic) => compile_error_text(session, diagnostic),
        _ => error.to_string(),
    }
}
/// A compile error at its line and column of the input being evaluated.
fn compile_error_text(session: &SessionHost<'_>, diagnostic: &crate::portable::Diagnostic) -> String {
    let compiler = super::registry_lock(&session.compiler);
    let Some((origin, at)) = compiler.input.as_ref()
        .and_then(|origin| Some((origin, origin.position(diagnostic.span.start)?)))
    else {
        return diagnostic.message.clone();
    };
    match origin.path() {
        Some(path) => format!("{}:{}:{}: {}", path.display(), at.line, at.column, diagnostic.message),
        None => format!("{} (line {}, column {})", diagnostic.message, at.line, at.column),
    }
}
/// A thrown error's message, as Clojure's REPL reports one, or else the thrown
/// value as `pr-str` prints it (#288).
fn exception_text(session: &mut SessionHost<'_>, value: &SessionValue) -> Result<String, SessionError> {
    if let Ok(ex_message) = session.eval("suss.core/ex-message") {
        let message = session.invoke(&ex_message, &[value])?;
        if let Some(text) = string_text(session, &message)? {
            return Ok(text);
        }
    }
    display(session, value)
}

/// REPL error text: an exhausted per-input budget names itself and the flag
/// that raises it instead of a Wasm backtrace (#289). Runtime traps spend the
/// evaluation budget; macro definitions retag theirs as diagnostics
/// ([`preparation_error`]). Only diagnostics that wrap the per-input
/// compilation budget qualify, never the compiler's fixed internal counters.
pub fn repl_error_display(
    runtime: &mut Session,
    macros: &crate::portable_macros::CompiledMacros,
    error: &SessionError,
) -> String {
    operation_error_display(runtime, macros, error, ", or omit it for no limit")
}

/// Expression evaluation keeps finite defaults even when the flags are omitted.
pub fn eval_error_display(
    runtime: &mut Session,
    macros: &crate::portable_macros::CompiledMacros,
    error: &SessionError,
) -> String {
    operation_error_display(runtime, macros, error, "")
}

fn operation_error_display(
    runtime: &mut Session,
    macros: &crate::portable_macros::CompiledMacros,
    error: &SessionError,
    hint: &str,
) -> String {
    let evaluation = runtime.options().fuel_per_operation;
    let compilation = crate::portable::ExpansionHost::expansion_work_fuel(macros);
    let exhausted = |budget: &str, limit: u64, flag: &str| {
        format!("{budget} fuel exhausted (limit {limit} per input); raise it with {flag}{hint}")
    };
    let compiling = match error {
        SessionError::Compile(diagnostic) => Some(&diagnostic.message),
        SessionError::Module(diagnostic) => Some(&diagnostic.message),
        _ => None,
    };
    match error {
        _ if compiling.is_some_and(|message| message.contains("Expansion fuel exhausted")) => error_display(runtime, error),
        SessionError::Trap(trap)
            if evaluation != u64::MAX
                && trap.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel) =>
        {
            exhausted("Evaluation", evaluation, "--fuel")
        }
        _ if compilation != u64::MAX && compiling.is_some_and(|message| compilation_budget_spent(message)) =>
        {
            exhausted("Compilation", compilation, "--compile-fuel")
        }
        _ => error_display(runtime, error),
    }
}

fn compilation_budget_spent(message: &str) -> bool {
    !message.contains("Interrupted")
        && (message.contains("all fuel consumed by WebAssembly")
            || message.contains("budget exhausted")
            || message.contains("Macro expansion native work fuel exhausted")
            || message.contains("IR verification fuel exhausted"))
}

/// A trap during source preparation or macro definition spends compilation
/// fuel even when a local macro shares the runtime store.
fn preparation_error(error: SessionError, span: std::ops::Range<usize>) -> SessionError {
    match error {
        SessionError::Trap(trap)
            if trap.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel) =>
        {
            SessionError::Compile(crate::portable::Diagnostic {
                span,
                message: format!("Compilation budget exhausted: {trap:#}"),
            })
        }
        error => error,
    }
}

/// Evaluate actual parsed forms once, retaining a separate compiled macro Store.
/// A standalone source definition returns its actual compile-time function value.
pub fn evaluate_compiled(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    source: &str,
) -> Result<String, SessionError> {
    evaluate_compiled_with_display(runtime, macros, source, &mut NativeDisplay::default())
}
pub fn evaluate_compiled_with_display(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    source: &str,
    display: &mut NativeDisplay,
) -> Result<String, SessionError> {
    let value = evaluate_compiled_value(runtime, macros, source)?;
    display_compiled_value(runtime, macros, &value, display)
}

/// Retain the result in the Store that owns it until explicit display.
pub enum CompiledValue {
    Runtime(SessionValue),
    Macro(SessionValue),
    /// A definition's var, displayed as `#'ns/name` without its value (#288).
    Var(String),
}
fn var_text(namespace: &str, name: &str) -> String {
    format!("#'{namespace}/{name}")
}
/// The var an input's value stands for, unless a conditional `def` didn't run.
fn result_var(
    session: &mut Session,
    definition: Option<crate::portable::hir::ResultDefinition>,
    value: &SessionValue,
) -> Result<Option<String>, SessionError> {
    let Some(definition) = definition else {
        return Ok(None);
    };
    if definition.conditional && matches!(inspect_display(session, value)?, Output::Literal("nil"))
    {
        return Ok(None);
    }
    Ok(Some(var_text(
        definition.global.namespace(),
        definition.global.name(),
    )))
}
/// Evaluating or printing an input can realize an infinite sequence until the
/// heap is full. The history would keep it, and no later input could run.
fn forget_after_full_heap<T>(runtime: &mut Session, result: &Result<T, SessionError>) -> Result<(), SessionError> {
    if matches!(result, Err(SessionError::Host(error)) if error.is::<wasmtime::GcHeapOutOfMemory<()>>())
        && runtime.bootstrap_core
    {
        let forget = runtime.data_core_root("forget-repl-values!")?;
        runtime.invoke(&forget, &[])?;
    }
    Ok(())
}
pub fn display_compiled_value(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    value: &CompiledValue,
    display: &mut NativeDisplay,
) -> Result<String, SessionError> {
    match value {
        CompiledValue::Runtime(value) => {
            let result = display.display(runtime, value);
            forget_after_full_heap(runtime, &result)?;
            result
        }
        CompiledValue::Macro(value) => macros.display_value(value),
        CompiledValue::Var(text) => Ok(text.clone()),
    }
}
/// Report errors at positions in this input, including its reader errors.
pub fn locate_input(runtime: &mut Session, source: &str) -> crate::portable::SourceOrigin {
    super::thrown::forget();
    let origin = crate::portable::SourceOrigin::new(source, None);
    super::registry_lock(&runtime.compiler).input = Some(origin.clone());
    origin
}
pub fn evaluate_compiled_value(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    source: &str,
) -> Result<CompiledValue, SessionError> {
    with_input_budget(macros.repl_expansion_fuel, || {
        let _memory = crate::portable::memory::operation().map_err(SessionError::Compile)?;
        runtime.attach_expander(macros);
        let origin = locate_input(runtime, source);
        let mut forms = read_script_forms(source)?;
        reload_required(runtime, macros, &mut forms)?;
        evaluate_forms_compiled(runtime, macros, forms, source.len(), &origin)
    })
}

/// Match ordinary inputs for namespace commands in both terminal frontends.
pub fn namespace_command(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    command: &str,
    namespace: &str,
) -> Result<(), SessionError> {
    // The command has no source text of its own to locate errors in.
    super::registry_lock(&runtime.compiler).input = None;
    with_input_budget(macros.repl_expansion_fuel, || match command {
        ":load" => runtime.load_namespace_with_macros(namespace, macros).map(drop),
        ":reload" | ":reload-all" => runtime
            .reload_namespace_with_macros(namespace, command == ":reload-all", macros)
            .map(drop),
        ":in-ns" => runtime.enter_namespace(namespace),
        _ => Err(wasmtime::Error::msg(format!("Unknown namespace command {command}")).into()),
    })
}

/// `(require 'lib :reload)` reads the library again, then adds its aliases as
/// an ordinary require does.
fn reload_required(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    forms: &mut [suss_reader::forms::Form],
) -> Result<(), SessionError> {
    if let Some((names, all)) = runtime.take_reload(forms)? {
        for name in names {
            runtime.reload_namespace_with_macros(&name, all, macros)?;
        }
    }
    Ok(())
}

fn with_input_budget<T>(limit: Option<u64>, evaluate: impl FnOnce() -> T) -> T {
    match limit {
        Some(fuel) => crate::portable::expansion::Expansion::limited(fuel).run(evaluate),
        None => evaluate(),
    }
}

/// Execute script forms in textual order in one Runtime and one Macro Store.
/// Parse the complete input before effects, and retain its original source spans.
pub fn evaluate_script_compiled(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    source: &str,
    path: Option<std::path::PathBuf>,
) -> Result<String, SessionError> {
    evaluate_script_with_display(runtime, macros, source, path, true)
}

/// Launchers that discard the result must never print or realize lazy values.
pub fn evaluate_script_with_display(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    source: &str,
    path: Option<std::path::PathBuf>,
    display_result: bool,
) -> Result<String, SessionError> {
    let _memory = crate::portable::memory::operation().map_err(SessionError::Compile)?;
    runtime.attach_expander(macros);
    let origin = crate::portable::SourceOrigin::new(source, path);
    super::registry_lock(&runtime.compiler).input = Some(origin.clone());
    let mut forms = read_script_forms(source)?;
    reload_required(runtime, macros, &mut forms)?;
    let recorded = crate::portable::ExpansionHost::helper_revision(macros);
    let ((prepared, completed, catalog), preparation) = runtime.prepare_source_input(macros, |snapshot, expander| {
        let (prepared, completed) = prepare_script_module(snapshot.clone(), expander, forms, source.len(), &origin)?;
        let mut namespaces = std::collections::BTreeSet::new();
        let mut meter = |work| expander.charge_expansion_work(work, 0..source.len());
        for input in &prepared {
            if let Some(publication) = input.publication() { namespaces.extend(publication.macro_namespaces(&mut meter).map_err(SessionError::Compile)?); }
        }
        let catalog = completed.environment.macro_catalog_publication(&namespaces, &mut meter).map_err(SessionError::Compile)?;
        catalog.charge(&mut meter).map_err(SessionError::Compile)?;
        Ok((prepared, completed, catalog))
    }).map_err(|error| preparation_error(error, 0..source.len()))?;
    runtime.reserve_source_identities(&completed.environment);
    let mut catalog = Some(catalog);
    let mut preparation = Some(preparation);
    let definitions = runtime.new_definitions(macros, recorded);
    // All runtime compilation succeeds before any input/dependency initializer.
    let mut linked = false;
    let outcome = (|| {
    let mut result = "nil".to_owned();
    let mut display = NativeDisplay::default();
    let mut prepared = prepared.into_iter().peekable();
    while let Some(input) = prepared.next() {
        let final_form = display_result && prepared.peek().is_none();
        match input {
            PreparedScript::Macro(value, _) if final_form => result = value,
            PreparedScript::Macro(_, _) => {}
            PreparedScript::Runtime(mut input, publication) => {
                let namespace = input.session_namespace(runtime.phase())?;
                let definition = input.fragment.definition.clone();
                let value = {
                let _budget = runtime.operation_budget_scope()?;
                if let Some(publication) = publication {
                    let mut environment = runtime.compilation_snapshot().environment;
                    let mut meter = |work| runtime.charge_host_work(work);
                    if let Some(catalog) = &catalog {
                        catalog.apply_catalog(&mut environment, &mut meter)?;
                    }
                    publication.apply_runtime(&mut environment, &mut meter)?;
                    input.fragment.environment = environment;
                }
                runtime.eval_prepared_with_link(input, &mut linked, |runtime| {
                    catalog.take();
                    match preparation.take() {
                        Some(preparation) => runtime.finish_source_input(preparation, macros, true),
                        None => Ok(()),
                    }
                })?
                };
                if let Some(identity) = namespace {
                    super::registry_lock(&runtime.compiler).declare_inline(identity);
                }
                if final_form {
                    result = match result_var(runtime, definition, &value)? {
                        Some(var) => var,
                        None => display.display(runtime, &value)?,
                    };
                }
            }
        }
    }
    if let Some(catalog) = catalog.take() {
        let _budget = runtime.operation_budget_scope()?;
        let mut environment = runtime.compilation_snapshot().environment;
        catalog.apply_catalog(&mut environment, &mut |work| runtime.charge_host_work(work))?;
        runtime.publish_source_catalog(environment);
    }
    Ok(result)
    })();
    let cleanup = match preparation {
        Some(preparation) => runtime.finish_source_input(preparation, macros, outcome.is_ok()),
        None => Ok(()),
    };
    runtime.settle_definitions(macros, definitions, outcome.is_err())?;
    match outcome { Err(error) => Err(error), Ok(value) => { cleanup?; Ok(value) } }
}

pub(crate) fn read_script_forms(
    source: &str,
) -> Result<Vec<suss_reader::forms::Form>, SessionError> {
    crate::portable::memory::read_forms(source, None)
        .and_then(suss_reader::forms::resolve_conditionals)
        .map_err(|error| {
            SessionError::Compile(crate::portable::Diagnostic {
                span: error.span,
                message: error.message,
            })
        })
}

/// Shared staged source preparation: compiler facts and compiled macro effects,
/// with no Runtime execution or Store requirement.
pub(crate) enum PreparedScript {
    Runtime(crate::portable::modules::PreparedInput, Option<crate::portable::resolve::Publication>),
    Macro(String, Option<crate::portable::resolve::Publication>),
}
impl PreparedScript {
    fn publication(&self) -> Option<&crate::portable::resolve::Publication> {
        match self { Self::Runtime(_, publication) | Self::Macro(_, publication) => publication.as_ref() }
    }
}
/// Return the completed immutable input snapshot for multi-source AOT batches.
/// The ordinary script entrypoint retains its existing result and transaction.
pub(crate) fn prepare_script_compiled_batch(
    snapshot: crate::portable_session::CompilationSnapshot,
    macros: &mut dyn crate::portable::ExpansionHost,
    forms: Vec<suss_reader::forms::Form>,
    source_len: usize,
    origin: &crate::portable::SourceOrigin,
) -> Result<
    (
        Vec<PreparedScript>,
        crate::portable_session::CompilationSnapshot,
    ),
    SessionError,
> {
    let _operation = macros.persistent_macro_context()
        .and_then(|context| context.downcast_ref::<crate::portable_macros::MacroService>())
        .map(crate::portable_macros::MacroService::operation);
    crate::portable::ExpansionHost::begin_declarations(macros).map_err(SessionError::Compile)?;
    let result = prepare_script_module(snapshot, macros, forms, source_len, origin);
    let cleanup = crate::portable::ExpansionHost::end_declarations(macros, result.is_ok()).map_err(SessionError::Compile);
    match result { Err(error) => Err(error), Ok(value) => { cleanup?; Ok(value) } }
}
pub(crate) fn prepare_script_module(
    snapshot: crate::portable_session::CompilationSnapshot,
    macros: &mut dyn crate::portable::ExpansionHost,
    forms: Vec<suss_reader::forms::Form>,
    source_len: usize,
    origin: &crate::portable::SourceOrigin,
) -> Result<(Vec<PreparedScript>, crate::portable_session::CompilationSnapshot), SessionError> {
    macros.begin_source_module(origin).map_err(SessionError::Compile)?;
    let result = prepare_script_declarations(snapshot, macros, forms, source_len, origin);
    let cleanup = macros.end_source_module().map_err(SessionError::Compile);
    match result { Err(error) => Err(error), Ok(value) => { cleanup?; Ok(value) } }
}
fn prepare_script_declarations(
    mut snapshot: crate::portable_session::CompilationSnapshot,
    macros: &mut dyn crate::portable::ExpansionHost,
    forms: Vec<suss_reader::forms::Form>, source_len: usize,
    origin: &crate::portable::SourceOrigin,
) -> Result<(Vec<PreparedScript>, crate::portable_session::CompilationSnapshot), SessionError> {
        let mut prepared = Vec::new();
        let mut forms = std::collections::VecDeque::from(forms);
        // How many of the next forms an earlier one left to prepare.
        let mut left: usize = 0;
        while let Some(form) = forms.pop_front() {
            let detached = (left > 0).then(|| origin.detached());
            if crate::portable::source::starts_namespace(&form) { macros.declare_source_namespace(&form).map_err(SessionError::Compile)?; }
            let definition = matches!(&form.kind, suss_reader::forms::Kind::List(items)
            if matches!(items.first().map(|head| &head.kind),
                Some(suss_reader::forms::Kind::Symbol(symbol))
                if snapshot.environment.resolves_bootstrap_name(snapshot.phase(), symbol, "defmacro")));
            let var = if definition {
                let namespace = snapshot.environment.current_namespace(snapshot.phase()).to_owned();
                Some(match defined_name(&form) {
                    Some(name) => var_text(&namespace, name),
                    None => String::new(),
                })
            } else { None };
            // Source declarations use the same analyzer/expander path as
            // dependency modules. Their real phase owner enters the snapshot;
            // caller-owned eval declarations remain in their native catalog.
            let super::inputs::StagedInput {mut input, publication} =
                snapshot.stage_input(vec![form], 0..source_len, macros, Some(detached.as_ref().unwrap_or(origin)))?;
            // A `do` or an expansion that changes the namespace continues there.
            left = left.saturating_sub(1) + input.fragment.rest.len();
            for form in std::mem::take(&mut input.fragment.rest).into_iter().rev() { forms.push_front(form); }
            prepared.push(match var {
                Some(var) => PreparedScript::Macro(var, publication),
                None => PreparedScript::Runtime(input, publication),
            });
        }
    Ok((prepared, snapshot))
}

fn evaluate_forms_compiled(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
    mut forms: Vec<suss_reader::forms::Form>,
    source_len: usize,
    origin: &crate::portable::SourceOrigin,
) -> Result<CompiledValue, SessionError> {
    if forms.len() == 1 {
        if let suss_reader::forms::Kind::List(items) = &forms[0].kind {
            if let Some(suss_reader::forms::Form {
                kind: suss_reader::forms::Kind::Symbol(symbol),
                ..
            }) = items.first()
            {
                if runtime.resolves_macro_definition(symbol) {
                    // Resolve aliases/refers through the actual Runtime scope;
                    // only the structural bootstrap head is canonicalized.
                    let suss_reader::forms::Kind::List(items) = &mut forms[0].kind else {
                        unreachable!()
                    };
                    items[0].kind = suss_reader::forms::Kind::Symbol(suss_reader::Symbol {
                        namespace: Some("suss.core".into()),
                        name: "defmacro".into(),
                    });
                    macros.enter_namespace(&runtime.current_namespace())?;
                    let form = forms.into_iter().next().unwrap();
                    let name = defined_name(&form).map(str::to_owned);
                    let var = name.as_ref().map(|name| var_text(&runtime.current_namespace(), name));
                    let environment = runtime.compilation_snapshot().environment;
                    let value = macros
                        .define_form_with_origin(form, 0..source_len, Some(origin), Some(&environment))
                        .map_err(|error| preparation_error(error, 0..source_len))?;
                    if let Some(name) = &name {
                        runtime.record_entered_macro(name, crate::portable::ExpansionHost::macro_binding_owner(
                            macros, &runtime.current_namespace(), name));
                    }
                    return Ok(match var {
                        Some(var) => CompiledValue::Var(var),
                        None => CompiledValue::Macro(value),
                    });
                }
            }
        }
    }
    let result = runtime.eval_input_with_macros(macros, |snapshot, expander| {
        snapshot.prepare_inputs(forms, 0..source_len, expander, Some(origin))
    });
    // Only values owned by the Runtime store can enter its history. A
    // compile error or an expansion in the separate Macro store leaves it
    // alone. Keep the actual value, never its display string.
    if runtime.bootstrap_core {
        match &result {
            Ok((value, _)) => {
                let record = runtime.data_core_root("record-repl-value!")?;
                runtime.invoke(&record, &[value])?;
            }
            Err(SessionError::Language(error)) => {
                let record = runtime.data_core_root("record-repl-error!")?;
                runtime.invoke(&record, &[error])?;
            }
            Err(_) => forget_after_full_heap(runtime, &result)?,
        }
    }
    let (value, definition) = result?;
    Ok(match result_var(runtime, definition, &value)? {
        Some(var) => CompiledValue::Var(var),
        None => CompiledValue::Runtime(value),
    })
}
/// The name a `defmacro` form defines.
fn defined_name(form: &suss_reader::forms::Form) -> Option<&str> {
    match &form.kind {
        suss_reader::forms::Kind::List(items) => match items.get(1).map(|name| &name.kind) {
            Some(suss_reader::forms::Kind::Symbol(name)) => Some(&name.name),
            _ => None,
        },
        _ => None,
    }
}
/// Provision both replacement Stores before discarding either previous phase.
pub fn reset_compiled(
    runtime: &mut Session,
    macros: &mut crate::portable_macros::CompiledMacros,
) -> Result<(), SessionError> {
    let replacement_runtime = runtime.replacement()?;
    let replacement_macros = macros.replacement()?;
    runtime.retire_for_reset()?;
    macros.retire_for_reset()?;
    *runtime = replacement_runtime;
    *macros = replacement_macros;
    Ok(())
}
