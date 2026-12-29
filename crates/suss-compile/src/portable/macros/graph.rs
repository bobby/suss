//! Original bounded transport of actual compiler analysis graphs.
//! This preserves native facts and sharing; source-level &env schema is separate.
#[macro_use]
mod field_entry_work;
mod forms;
mod environment;
mod declarations;
mod bindings;
mod ast;
use crate::portable::{
    self,
    hir::{
        self, Expression, FieldBinding, FunctionScope, Hir, Literal, LocalBinding, SourceNamespace,
        SourceRole,
    },
};
use crate::{
    portable_macro_data::{FormBridge, MetadataShape},
    portable_session::{SessionHost, SessionError, SessionValue},
};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
};
use suss_reader::forms::{Form, Kind};
#[cfg(all(test, not(suss_generator)))]
use crate::portable_session::Session;

mod raw_keys;
mod initializer_plan;
#[cfg(all(test, not(suss_generator)))]
mod plan_scratch_tests;
#[cfg(all(test, not(suss_generator)))]
mod binding_sort_tests;
mod occurrence_work;
mod materialization_index;
use raw_keys::{Interner, KeyId, Plan};

type Value = usize;
type Result<T> = std::result::Result<T, SessionError>;

// Guest string comparison uses UTF-16, including the ordering of astral names
// relative to BMP private-use names. Keep sorting fallible so fuel exhaustion
// or cancellation stops native work without violating a sort comparator's
// total-order contract.
fn sort_binding_names<'a>(
    names: &mut [&'a str],
    scratch: &mut [&'a str],
    charge: &mut impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    if names.len() < 2 {
        return Ok(());
    }
    let mid = names.len() / 2;
    sort_binding_names(&mut names[..mid], &mut scratch[..mid], charge)?;
    sort_binding_names(&mut names[mid..], &mut scratch[mid..], charge)?;
    // Persistent namespace indexes commonly supply ordered runs. Once both
    // halves are sorted, an ordered boundary proves that no merge or copy is
    // needed. Charge the comparison just as the merge comparisons below.
    charge(names[mid - 1].len().min(names[mid].len()).saturating_add(1))?;
    if names[mid - 1].encode_utf16().cmp(names[mid].encode_utf16()) != Ordering::Greater {
        return Ok(());
    }
    charge(names.len().saturating_mul(2))?;
    let (mut left, mut right) = (0, mid);
    for slot in scratch.iter_mut() {
        let take_left = if left == mid {
            false
        } else if right == names.len() {
            true
        } else {
            charge(names[left].len().min(names[right].len()).saturating_add(1))?;
            names[left].encode_utf16().cmp(names[right].encode_utf16()) != Ordering::Greater
        };
        *slot = if take_left {
            let value = names[left];
            left += 1;
            value
        } else {
            let value = names[right];
            right += 1;
            value
        };
    }
    names.copy_from_slice(scratch);
    Ok(())
}

fn charge_origin_work(
    session: &mut SessionHost<'_>,
    span: std::ops::Range<usize>,
    units: u64,
) -> std::result::Result<(), portable::Diagnostic> {
    session.charge_host_work(units).map_err(|error| portable::Diagnostic {
        span,
        message: error.to_string(),
    })
}

// Reader APIs use Diagnostics, but metering errors keep their original typed
// SessionError. Never relabel fuel/cancellation as a source syntax failure.
fn preserve_source_error<T>(
    span: std::ops::Range<usize>,
    charge: &mut impl FnMut(u64) -> Result<()>,
    operation: impl FnOnce(&mut dyn FnMut(u64) -> std::result::Result<(), portable::Diagnostic>)
        -> std::result::Result<T, portable::Diagnostic>,
) -> Result<T> {
    let mut original = None;
    let result = operation(&mut |units| charge(units).map_err(|error| {
        let diagnostic = portable::Diagnostic { span: span.clone(), message: error.to_string() };
        if original.is_none() { original = Some(error); }
        diagnostic
    }));
    match original {
        Some(error) => Err(error),
        None => result.map_err(SessionError::Compile),
    }
}

fn symbol_position(
    session: &mut SessionHost<'_>,
    origin: &portable::SourceOrigin,
    form: &Form,
) -> Result<Option<portable::SourcePosition>> {
    origin
        .symbol_position_metered(form, &mut |work| {
            charge_origin_work(session, form.span.clone(), work)
        })
        .map_err(|error| SessionError::Host(wasmtime::Error::msg(error.to_string())))
}

/// Content identity for an immutable namespace snapshot. Equivalent snapshots
/// can be allocated at separate source-analysis boundaries. Declaration
/// revisions remain identity-bearing, so their Arc identities are part of the
/// key rather than comparing their user-visible fields.
#[derive(Debug, Clone)]
struct NamespaceKey(Arc<SourceNamespace>);
impl NamespaceKey {
    fn new(namespace: &Arc<SourceNamespace>) -> Self {
        Self(namespace.clone())
    }
    fn compare_declarations(
        left: &portable::persistent::PersistentMap<portable::resolve::Global, Arc<portable::resolve::DefinitionInfo>>,
        right: &portable::persistent::PersistentMap<portable::resolve::Global, Arc<portable::resolve::DefinitionInfo>>,
    ) -> Ordering {
        let mut left = left.iter();
        let mut right = right.iter();
        loop {
            match (left.next(), right.next()) {
                (Some((left_global, left_info)), Some((right_global, right_info))) => {
                    let order = left_global.cmp(right_global).then_with(|| {
                        (Arc::as_ptr(left_info) as usize).cmp(&(Arc::as_ptr(right_info) as usize))
                    });
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
            }
        }
    }
}
impl PartialEq for NamespaceKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for NamespaceKey {}
impl PartialOrd for NamespaceKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for NamespaceKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let left = &self.0;
        let right = &other.0;
        left.namespace
            .cmp(&right.namespace)
            .then_with(|| left.aliases.cmp(&right.aliases))
            .then_with(|| left.refers.cmp(&right.refers))
            .then_with(|| left.used_refers.cmp(&right.used_refers))
            .then_with(|| left.renamed_refers.cmp(&right.renamed_refers))
            .then_with(|| left.excluded_core.cmp(&right.excluded_core))
            .then_with(|| left.macro_aliases.cmp(&right.macro_aliases))
            .then_with(|| left.macro_refers.cmp(&right.macro_refers))
            .then_with(|| left.used_macro_refers.cmp(&right.used_macro_refers))
            .then_with(|| left.renamed_macro_refers.cmp(&right.renamed_macro_refers))
            .then_with(|| Self::compare_declarations(&left.declarations, &right.declarations))
            .then_with(|| left.identities.cmp(&right.identities))
    }
}

// Iterative validation keeps guest-facing reader forms off the Rust call stack.
// Every visit, normalized metadata pass, and text unit is charged to the active
// Session operation instead of a second per-form quota.
fn validate_form_data(form: &Form, charge: &mut impl FnMut(u64) -> Result<()>) -> Result<()> {
    let mut pending = vec![form];
    while let Some(form) = pending.pop() {
        let text_units = match &form.kind {
            Kind::String(value) => value.len(),
            Kind::Symbol(value) => value.to_string().encode_utf16().count(),
            Kind::Keyword(value) => {
                value.name.encode_utf16().count()
                    + value
                        .namespace
                        .as_ref()
                        .map_or(0, |ns| ns.encode_utf16().count() + 1)
            }
            _ => 0,
        };
        charge(1u64.saturating_add(text_units as u64))?;
        match &form.kind {
            Kind::List(items) | Kind::Vector(items) | Kind::Map(items) | Kind::Set(items) => {
                if matches!(form.kind, Kind::Map(_)) && items.len() % 2 != 0 {
                    return Err(SessionError::Host(wasmtime::Error::msg(
                        "Macro form map requires paired entries",
                    )));
                }
                pending.extend(items.iter().rev());
            }
            Kind::Tagged { form: target, .. } => pending.push(target),
            Kind::Conditional(_)
            | Kind::SplicingConditional(_)
            | Kind::Discard(_)
            | Kind::Prefix { .. } => {
                return Err(SessionError::Host(wasmtime::Error::msg(
                    "Native macro data requires resolved reader prefixes",
                )));
            }
            _ => {}
        }
        if !form.metadata.is_empty() {
            if !matches!(
                form.kind,
                Kind::Symbol(_)
                    | Kind::List(_)
                    | Kind::Vector(_)
                    | Kind::Map(_)
                    | Kind::Set(_)
                    | Kind::Tagged { .. }
            ) {
                return Err(SessionError::Host(wasmtime::Error::msg(
                    "Metadata requires a symbol or collection",
                )));
            }
            // Normalize and clone metadata within the same graph work budget.
            charge(form.metadata.len() as u64)?;
            let pairs = preserve_source_error(form.span.clone(), charge, |charge| {
                hir::reader_metadata_pairs_metered(form, &mut |work| charge(work))
            })?;
            let normalized = Form {
                span: form.span.clone(),
                metadata: vec![],
                kind: Kind::Map(pairs),
            };
            // Keep the temporary alive until it is visited below by validating
            // it immediately with a second iterative stack.
            let mut metadata_pending = vec![&normalized];
            while let Some(item) = metadata_pending.pop() {
                let used = match &item.kind {
                    Kind::String(value) => value.len(),
                    Kind::Symbol(value) => value.to_string().encode_utf16().count(),
                    Kind::Keyword(value) => {
                        value.name.encode_utf16().count()
                            + value
                                .namespace
                                .as_ref()
                                .map_or(0, |ns| ns.encode_utf16().count() + 1)
                    }
                    _ => 0,
                };
                charge(1u64.saturating_add(used as u64))?;
                match &item.kind {
                    Kind::Map(items) if items.len() % 2 == 0 => {
                        metadata_pending.extend(items.iter().rev())
                    }
                    Kind::Map(_) => {
                        return Err(SessionError::Host(wasmtime::Error::msg(
                            "Macro form map requires paired entries",
                        )));
                    }
                    Kind::List(items) | Kind::Vector(items) | Kind::Set(items) => {
                        metadata_pending.extend(items.iter().rev())
                    }
                    Kind::Tagged { form: target, .. } => metadata_pending.push(target),
                    Kind::Conditional(_)
                    | Kind::SplicingConditional(_)
                    | Kind::Discard(_)
                    | Kind::Prefix { .. } => {
                        return Err(SessionError::Host(wasmtime::Error::msg(
                            "Native macro data requires resolved reader prefixes",
                        )));
                    }
                    _ => {}
                }
            }
        }
        pending.extend(form.metadata.iter().rev());
    }
    Ok(())
}

// Exact, framed runtime reader-data identity: metadata/order and binary64 bits
// remain distinct. Bare byte spans are not carried by FormBridge; source positions
// remain in the actual reader metadata and separate compiler records. This is
// local graph sharing, not a persisted artifact key.
#[cfg(all(test, not(suss_generator)))]
fn form_key(form: &Form) -> Result<Vec<u8>> {
    form_key_metered(form, &mut |_| Ok(()))
}

#[cfg(all(test, not(suss_generator)))]
fn form_key_metered(form: &Form, charge: &mut impl FnMut(u64) -> Result<()>) -> Result<Vec<u8>> {
    enum Task<'a> {
        Form(&'a Form),
        Kind(&'a Form),
    }
    fn append(
        key: &mut Vec<u8>,
        bytes: &[u8],
        charge: &mut impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        charge(bytes.len() as u64)?;
        key.extend_from_slice(bytes);
        Ok(())
    }
    fn write_size(
        key: &mut Vec<u8>,
        value: usize,
        charge: &mut impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        append(key, &(value as u64).to_le_bytes(), charge)
    }
    fn write_text(
        key: &mut Vec<u8>,
        value: &str,
        charge: &mut impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        write_size(key, value.len(), charge)?;
        append(key, value.as_bytes(), charge)
    }
    fn write_identifier(
        key: &mut Vec<u8>,
        namespace: Option<&str>,
        name: &str,
        charge: &mut impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        append(key, &[u8::from(namespace.is_some())], charge)?;
        if let Some(namespace) = namespace {
            write_text(key, namespace, charge)?;
        }
        write_text(key, name, charge)
    }
    let mut key = Vec::new();
    let mut pending = vec![Task::Form(form)];
    while let Some(task) = pending.pop() {
        match task {
            Task::Form(form) => {
                charge(1)?;
                write_size(&mut key, form.metadata.len(), charge)?;
                pending.push(Task::Kind(form));
                pending.extend(form.metadata.iter().rev().map(Task::Form));
            }
            Task::Kind(form) => match &form.kind {
                Kind::NativeConstant { owner, index } => {
                    append(&mut key, &[19], charge)?;
                    append(&mut key, &owner.to_le_bytes(), charge)?;
                    append(&mut key, &index.to_le_bytes(), charge)?;
                }
                Kind::Nil => append(&mut key, &[0], charge)?,
                Kind::Bool(value) => append(&mut key, &[1, u8::from(*value)], charge)?,
                Kind::Number(value) => {
                    append(&mut key, &[2], charge)?;
                    append(&mut key, &value.to_bits().to_le_bytes(), charge)?;
                }
                Kind::Long(value) => {
                    append(&mut key, &[17], charge)?;
                    append(&mut key, &value.to_le_bytes(), charge)?;
                }
                Kind::Pattern(_) => return Err(SessionError::Host(wasmtime::Error::msg("Pattern identity requires the graph-local interner"))),
                Kind::Instant(value) => {
                    append(&mut key, &[21], charge)?;
                    append(&mut key, &value.0.to_le_bytes(), charge)?;
                }
                Kind::Uuid(value) => {
                    append(&mut key, &[18], charge)?;
                    append(&mut key, &value.most.to_le_bytes(), charge)?;
                    append(&mut key, &value.least.to_le_bytes(), charge)?;
                }
                Kind::Exact(value) => {
                    append(&mut key, &[16], charge)?;
                    write_text(&mut key, &value.text, charge)?;
                }
                Kind::String(value) => {
                    append(&mut key, &[3], charge)?;
                    write_size(&mut key, value.len(), charge)?;
                    for unit in value {
                        append(&mut key, &unit.to_le_bytes(), charge)?;
                    }
                }
                Kind::Symbol(value) => {
                    append(&mut key, &[4], charge)?;
                    write_identifier(&mut key, value.namespace.as_deref(), &value.name, charge)?;
                }
                Kind::Keyword(value) => {
                    append(&mut key, &[5], charge)?;
                    write_identifier(&mut key, value.namespace.as_deref(), &value.name, charge)?;
                }
                Kind::AutoKeyword(value) => {
                    append(&mut key, &[15], charge)?;
                    write_identifier(&mut key, value.namespace.as_deref(), &value.name, charge)?;
                }
                Kind::List(items)
                | Kind::Vector(items)
                | Kind::Set(items)
                | Kind::Map(items)
                | Kind::Conditional(items)
                | Kind::SplicingConditional(items) => {
                    let tag = match &form.kind {
                        Kind::List(_) => 6,
                        Kind::Vector(_) => 7,
                        Kind::Set(_) => 8,
                        Kind::Map(_) => 9,
                        Kind::Conditional(_) => 10,
                        Kind::SplicingConditional(_) => 13,
                        _ => unreachable!(),
                    };
                    append(&mut key, &[tag], charge)?;
                    write_size(&mut key, items.len(), charge)?;
                    pending.extend(items.iter().rev().map(Task::Form));
                }
                Kind::Discard(value) => {
                    append(&mut key, &[11], charge)?;
                    pending.push(Task::Form(value));
                }
                Kind::Prefix { operator, target } => {
                    append(&mut key, &[12], charge)?;
                    pending.push(Task::Form(target));
                    pending.push(Task::Form(operator));
                }
                Kind::Tagged { tag, form } => {
                    append(&mut key, &[14], charge)?;
                    write_identifier(&mut key, tag.namespace.as_deref(), &tag.name, charge)?;
                    pending.push(Task::Form(form));
                }
            },
        }
    }
    Ok(key)
}

enum Recipe {
    Scalar(Literal),
    Identifier {
        namespace: Option<String>,
        name: String,
        keyword: bool,
    },
    Form(Form),
    List(Vec<Value>),
    ReaderMap(Vec<(Value, Value)>),
    ReaderVector(Vec<Value>),
    ReaderSet(Vec<Value>),
    Metadata {
        shape: MetadataShape,
        value: Value,
        metadata: Value,
        set_items: Vec<Value>,
    },
    Map(Vec<(Value, Value)>),
    Vector(Vec<Value>),
    /// Compiler-owned structural offsets; these have no reader occurrences.
    LongVector(Vec<i64>),
    Set(Vec<Value>),
    Alias(Value),
}
enum Task {
    Namespace(Arc<SourceNamespace>),
    Local(LocalBinding),
    Field(FieldBinding),
    Scope(Arc<FunctionScope>),
    Callable(Arc<hir::SourceCallable>),
    Ast(Hir),
    Lowering(Hir),
}

/// Memo tables own their source identities as well as the resulting GC roots.
/// Recipe memo tables live for one build; transported data is immutable
/// Clojure data (design decision 2026-10-25). An owned revision pointer is not
/// an artifact cache key.
pub struct AnalysisGraph<'a, 'store> {
    bridge: &'a FormBridge,
    session: &'a mut SessionHost<'store>,
    keys: BTreeMap<String, Value>,
    symbols: BTreeMap<String, Value>,
    raw_keys: Interner,
    // Invocation-local empty storage only: no live keys, nodes or form references.
    form_plan: Plan,
    forms: Vec<Option<Value>>,
    maps: BTreeMap<Vec<(Value, Value)>, Value>,
    vectors: BTreeMap<Vec<Value>, Value>,
    declarations: BTreeMap<
        (portable::resolve::Global, usize),
        (Option<Arc<portable::resolve::DefinitionInfo>>, Value),
    >,
    locals: BTreeMap<(usize, usize, String), (LocalBinding, Value)>,
    fields: BTreeMap<usize, (FieldBinding, Value)>,
    scopes: BTreeMap<usize, (Arc<FunctionScope>, Value)>,
    callables: BTreeMap<usize, (Arc<hir::SourceCallable>, Value)>,
    namespaces: BTreeMap<usize, (Arc<SourceNamespace>, Value)>,
    namespace_contents: BTreeMap<NamespaceKey, Value>,
    asts: BTreeMap<usize, (Arc<hir::SourceAnalysis>, Value)>,
    recipes: Vec<Option<Recipe>>,
    jobs: VecDeque<(Value, Task)>,
    native_namespace_membership: bool,
    /// Whether definitions include their source and analyzed body.
    sources: bool,
}
impl<'a, 'store> AnalysisGraph<'a, 'store> {
    fn reader_key(&mut self, form: &Form) -> Result<KeyId> {
        let mut plan = Plan::default();
        let root = self.raw_keys.plan(form, &mut plan, &mut |units| {
            self.session.charge_host_work(units)
        })?;
        Ok(plan.nodes[root].key)
    }
    fn clone_form(&mut self, form: &Form) -> Result<Form> {
        crate::portable::clone_form_metered(form, &mut |units| {
            charge_origin_work(self.session, form.span.clone(), units)
        })
        .map_err(SessionError::Compile)
    }
    pub fn new(bridge: &'a FormBridge, session: &'a mut SessionHost<'store>) -> Self {
        Self {
            bridge,
            session,
            keys: BTreeMap::new(),
            symbols: BTreeMap::new(),
            raw_keys: Interner::default(),
            form_plan: Plan::default(),
            forms: Vec::new(),
            maps: BTreeMap::new(),
            vectors: BTreeMap::new(),
            declarations: BTreeMap::new(),
            locals: BTreeMap::new(),
            fields: BTreeMap::new(),
            scopes: BTreeMap::new(),
            callables: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            namespace_contents: BTreeMap::new(),
            asts: BTreeMap::new(),
            recipes: Vec::new(),
            jobs: VecDeque::new(),
            native_namespace_membership: false,
            sources: true,
        }
    }
    fn recipe(&mut self, recipe: Recipe) -> Result<Value> {
        crate::portable::memory::charge(crate::portable::memory::Stage::Graph,
            size_of::<Option<Recipe>>(), 0..0).map_err(SessionError::Compile)?;
        self.recipes.try_reserve(1).map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        self.charge(1)?;
        let id = self.recipes.len();
        self.recipes.push(Some(recipe));
        Ok(id)
    }
    fn task(&mut self, task: Task) -> Result<Value> {
        crate::portable::memory::charge(crate::portable::memory::Stage::Graph,
            size_of::<Option<Recipe>>() + size_of::<(Value,Task)>(), 0..0).map_err(SessionError::Compile)?;
        self.recipes.try_reserve(1).map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        self.jobs.try_reserve(1).map_err(|e| wasmtime::Error::msg(e.to_string()))?;
        self.charge(1)?;
        let id = self.recipes.len();
        self.recipes.push(None);
        self.jobs.push_back((id, task));
        Ok(id)
    }
    fn finish_recipes(&mut self) -> Result<()> {
        while let Some((id, task)) = self.jobs.pop_front() {
            match task {
                Task::Namespace(value) => self.namespace_record(id, &value, 0)?,
                Task::Local(value) => self.local_record(id, &value, 0)?,
                Task::Field(value) => self.field_record(id, &value, 0)?,
                Task::Scope(value) => self.scope_record(id, &value, 0)?,
                Task::Callable(value) => self.callable_record(id, &value, 0)?,
                Task::Ast(value) => self.ast_record(id, &value, 0)?,
                Task::Lowering(value) => self.lowering_record(id, &value, 0)?,
            };
            debug_assert!(self.recipes[id].is_some(), "task root was not finalized");
        }
        Ok(())
    }
    fn materialize(&mut self, root: Value) -> Result<SessionValue> {
        let result = self.materialize_using(root, self.bridge);
        self.raw_keys.trace_final();
        result
    }
    fn materialize_using(&mut self, root: Value, bridge: &FormBridge) -> Result<SessionValue> {
        self.session.charge_host_work(1)?;
        self.materialize_indexed(root, bridge, materialization_index::Dense)
    }
    fn materialize_indexed<I: materialization_index::Index>(&mut self, root: Value, bridge: &FormBridge,
        mut index: I) -> Result<SessionValue> {
        self.finish_recipes()?;
        fn dependencies(recipe: &Recipe) -> Vec<Value> {
            match recipe {
                Recipe::Alias(value) => vec![*value],
                Recipe::List(values)
                | Recipe::Vector(values)
                | Recipe::Set(values)
                | Recipe::ReaderVector(values)
                | Recipe::ReaderSet(values) => values.clone(),
                Recipe::Metadata {
                    value,
                    metadata,
                    set_items,
                    ..
                } => std::iter::once(*value)
                    .chain(set_items.iter().copied())
                    .chain(std::iter::once(*metadata))
                    .collect(),
                Recipe::Map(entries) | Recipe::ReaderMap(entries) => entries
                    .iter()
                    .flat_map(|(key, value)| [*key, *value])
                    .collect(),
                _ => vec![],
            }
        }
        fn dependency_count(recipe: &Recipe) -> usize {
            match recipe {
                Recipe::Alias(_) => 1,
                Recipe::List(values)
                | Recipe::Vector(values)
                | Recipe::Set(values)
                | Recipe::ReaderVector(values)
                | Recipe::ReaderSet(values) => values.len(),
                Recipe::Metadata { set_items, .. } => set_items.len().saturating_add(2),
                Recipe::Map(entries) | Recipe::ReaderMap(entries) => entries.len().saturating_mul(2),
                _ => 0,
            }
        }
        // One shared traversal, addressed either by exact recipe ID or by a
        // private native-ID ordinal. Dense retains its original 3N + N fees.
        let (mut state, mut repeat) = index.states(self.recipes.len(),
            &mut |n| self.session.charge_host_work(n))?;
        let mut postorder = index.postorder(self.recipes.len(),
            &mut |n| self.session.charge_host_work(n))?;
        let mut stack = vec![(root, false)];
        while let Some((id, finish)) = stack.pop() {
            let slot = index.enter(id, &mut state, &mut repeat,
                &mut |n| self.session.charge_host_work(n))?;
            if state[slot] == 2 {
                // Its incoming edge was already charged when queued. A shared
                // node that is fully checked needs no second validation visit;
                // reader occurrences retain their separate cold work budget.
                continue;
            }
            self.session.charge_host_work(1)?;
            let recipe = self.recipes[id].as_ref().expect("all graph tasks filled");
            if !finish {
                if state[slot] == 1 {
                    return Err(SessionError::Host(wasmtime::Error::msg(
                        "Cyclic compiler analysis graph",
                    )));
                }
                state[slot] = 1;
                stack.push((id, true));
                self.session.charge_host_work(dependency_count(recipe) as u64)?;
                let dependencies = dependencies(recipe);
                for dependency in dependencies.into_iter().rev() {
                    stack.push((dependency, false));
                }
            } else {
                self.session.charge_host_work(dependency_count(recipe) as u64)?;
                let dependencies = dependencies(recipe);
                repeat[slot] = match recipe {
                    Recipe::ReaderMap(_) | Recipe::ReaderSet(_) => true,
                    Recipe::List(_) | Recipe::ReaderVector(_) | Recipe::Metadata { .. } => {
                        matches!(
                            recipe,
                            Recipe::Metadata {
                                shape: MetadataShape::Set,
                                ..
                            }
                        ) || index.any_repeat(&dependencies, &repeat,
                            &mut |n| self.session.charge_host_work(n))?
                    }
                    // Immutable compiler record/namespace identities are sharing
                    // barriers, distinct from occurrences inside reader data.
                    _ => false,
                };
                state[slot] = 2;
                index.push_postorder(&mut postorder, id,
                    &mut |n| self.session.charge_host_work(n))?;
            }
        }
        struct Frame {
            id: Value,
            dependencies: Vec<Value>,
            next: usize,
            inputs: Vec<SessionValue>,
        }
        impl Frame {
            fn new(id: Value, recipe: &Recipe) -> Self {
                Self { id, dependencies: dependencies(recipe), next: 0, inputs: vec![] }
            }
        }
        // Count logical frame work on the compact DAG before any callbacks.
        // The actual traversal debits that work once; this planner debits only
        // its own counting/copying work, never a hypothetical expanded walk.
        // Seal membership before counting or entering any guest callback.
        let index = &index;
        let slots = state.len();
        let degree = |id: Value| dependency_count(self.recipes[id].as_ref().unwrap());
        let edges = |id: Value| dependencies(self.recipes[id].as_ref().unwrap());
        let mut charge = |n| self.session.charge_host_work(n);
        let work = if I::DENSE {
            occurrence_work::count(slots, root, &postorder, &repeat, degree, edges, &mut charge)?
        } else {
            occurrence_work::count_indexed(slots, root, &postorder, &repeat,
                degree, edges, |id, charge| index.slot(id, charge), &mut charge)?
        };
        let remaining = self.session.operation_fuel_remaining()?;
        if work.is_none_or(|work| work > remaining) {
            // Overflow proves that even a u64::MAX allowance cannot admit the
            // traversal. Exhaust using the same typed Store-fuel mechanism.
            self.session.charge_host_work(u64::MAX)?;
            self.session.charge_host_work(1)?;
            unreachable!("an insufficient or overflowing work count must exhaust fuel");
        }
        // Dense prepaid cache initialization in 3N. Sparse pays its actual R.
        if !I::DENSE { self.session.charge_host_work(slots as u64)?; }
        let mut cached: Vec<Option<SessionValue>> = vec![None; slots];
        let root_recipe = self.recipes[root].as_ref().unwrap();
        self.session
            .charge_host_work(dependency_count(root_recipe) as u64)?;
        let mut frames = vec![Frame::new(root, root_recipe)];
        // DAG storage remains bounded independently of occurrence execution.
        // Charge before descending or invoking callbacks; diamonds cannot expand
        // into unbounded work even when the distinct recipe count is small.
        while !frames.is_empty() {
            let frame = frames.last_mut().unwrap();
            if frame.next < frame.dependencies.len() {
                self.charge(1)?;
                let id = frame.dependencies[frame.next];
                frame.next += 1;
                let slot = index.slot(id, &mut |n| self.session.charge_host_work(n))?;
                if !repeat[slot]
                    && let Some(value) = &cached[slot]
                {
                    frame.inputs.push(value.clone());
                } else {
                    let recipe = self.recipes[id].as_ref().unwrap();
                    self.session
                        .charge_host_work(dependency_count(recipe) as u64)?;
                    frames.push(Frame::new(id, recipe));
                }
                continue;
            }
            let frame = frames.pop().unwrap();
            let slot = index.slot(frame.id, &mut |n| self.session.charge_host_work(n))?;
            self.charge(1)?;
            let inputs = frame.inputs;
            let recipe = self.recipes[frame.id].as_ref().unwrap();
            let value = match recipe {
                Recipe::Scalar(value) => bridge.scalar(self.session, value)?,
                Recipe::Identifier {
                    namespace,
                    name,
                    keyword,
                    ..
                } => bridge.identifier(self.session, namespace.as_deref(), name, *keyword, None)?,
                Recipe::Form(form) => {
                    let form = crate::portable::clone_form_metered(form, &mut |units| {
                        charge_origin_work(self.session, form.span.clone(), units)
                    })
                    .map_err(SessionError::Compile)?;
                    bridge.quote(self.session, form)?
                }
                Recipe::Alias(_) => inputs[0].clone(),
                Recipe::List(_) => bridge.list_values(self.session, &inputs)?,
                Recipe::LongVector(values) => {
                    self.session.charge_host_work(values.len() as u64)?;
                    let values = values.iter().map(|value| bridge.scalar(self.session, &Literal::Long(*value)))
                        .collect::<Result<Vec<_>>>()?;
                    bridge.vector_values(self.session, &values)?
                }
                Recipe::Vector(_) | Recipe::ReaderVector(_) => {
                    bridge.vector_values(self.session, &inputs)?
                }
                Recipe::Set(_) | Recipe::ReaderSet(_) => {
                    bridge.set_values(self.session, &inputs)?
                }
                Recipe::Map(_) | Recipe::ReaderMap(_) => bridge.map_values(
                    self.session,
                    &inputs
                        .chunks_exact(2)
                        .map(|pair| (pair[0].clone(), pair[1].clone()))
                        .collect::<Vec<_>>(),
                )?,
                Recipe::Metadata {
                    shape, set_items, ..
                } => bridge.with_form_metadata(
                    self.session,
                    *shape,
                    &inputs[0],
                    inputs.last().unwrap(),
                    &inputs[1..1 + set_items.len()],
                )?,
            };
            if !repeat[slot] {
                cached[slot] = Some(value.clone());
            }
            if let Some(parent) = frames.last_mut() {
                parent.inputs.push(value);
            } else {
                return Ok(value);
            }
        }
        unreachable!("graph has a root")
    }
}


#[cfg(all(test, not(suss_generator)))]
mod sharing_tests;
