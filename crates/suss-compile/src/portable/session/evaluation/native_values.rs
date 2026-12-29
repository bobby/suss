//! Authenticated native value transport. GC capabilities retain real source
//! roots; one shared invocation callback per destination never owns those roots.
//! The source Store is borrowed only synchronously or leased by its own service.
use crate::portable_session::gc::*;
use super::*;
mod operations;
mod namespace_catalog;
mod macro_vars;
mod function_namespace;
use crate::portable_macros::MacroServiceWeak;
use crate::runtime_abi::native_values as native_op;
use std::sync::Weak;
use suss_reader::forms::{Form, Kind};
use wasmtime::{AsContext, ExternRef, FieldType, StorageType, StructRef, StructRefPre, StructType};

mod transfer;
mod capability;
mod callback;
use capability::capability;
use super::super::suspended;

#[derive(Default)]
pub(super) struct Values {
    exports: Mutex<ExportCache>,
    imports: Mutex<Vec<Imported>>,
    depth: AtomicUsize,
    invoke: Mutex<Option<Func>>,
    capability: Mutex<Option<StructType>>,
}
#[derive(Default)]
struct ExportCache {
    // UID narrows the search; ref_eq on the actual root decides identity.
    by_uid: BTreeMap<i64, Vec<Weak<ForeignValue>>>,
    sweep_cursor: Option<i64>,
    sweep_until: Option<i64>,
}
struct Imported {
    source: Arc<ForeignValue>,
    local: OwnedRooted<AnyRef>,
}
struct ForeignValue {
    owner: u64,
    state: Weak<Evaluation>,
    service: Option<MacroService>,
    root: OwnedRooted<AnyRef>,
    // A hash is never authority for identity. Copies use the actual source UID
    // so authenticated equal handles also satisfy the hash/equality contract.
    uid: i64,
    kind: NativeKind,
}
enum NativeKind {
    Function {
        metadata: Option<Transfer>,
    },
    Materialized {
        form: Form,
        constants: BTreeMap<u64, Transfer>,
    },
    Nominal(LiveClass),
    ObjectArray,
}
#[derive(Clone, Copy)]
enum LiveClass {
    Var,
    VarUnbound,
    Cons,
    LazySeq,
    Namespace,
}
impl LiveClass {
    fn name(self) -> &'static str {
        match self {
            Self::Var => "Var",
            Self::VarUnbound => "VarUnbound",
            Self::Cons => "Cons",
            Self::LazySeq => "LazySeq",
            Self::Namespace => "Namespace",
        }
    }
    fn fields(self) -> usize {
        match self {
            Self::Var => 3,
            Self::VarUnbound => 1,
            Self::Cons | Self::LazySeq => 4,
            Self::Namespace => 2,
        }
    }
}
impl NativeKind {
    fn tag(&self) -> i32 {
        match self {
            Self::Function { .. } => native_op::FUNCTION,
            Self::Materialized { .. } => native_op::DATA,
            Self::Nominal(LiveClass::Var) => native_op::VAR,
            Self::Nominal(LiveClass::VarUnbound) => native_op::VAR_UNBOUND,
            Self::Nominal(LiveClass::Cons) => native_op::CONS,
            Self::Nominal(LiveClass::LazySeq) => native_op::LAZY_SEQ,
            Self::Nominal(LiveClass::Namespace) => native_op::NAMESPACE,
            Self::ObjectArray => native_op::OBJECT_ARRAY,
        }
    }
}
pub(crate) struct ValuesScope(Arc<Evaluation>);
impl Drop for ValuesScope {
    fn drop(&mut self) {
        if self.0.values.depth.fetch_sub(1, Ordering::SeqCst) == 1 {
            let old = std::mem::take(&mut *registry_lock(&self.0.values.imports));
            drop(old);
        }
    }
}
impl Values {
    pub(super) fn clear(&self) {
        let imports = std::mem::take(&mut *registry_lock(&self.imports));
        let exports = std::mem::take(&mut *registry_lock(&self.exports));
        drop((imports, exports));
        registry_lock(&self.invoke).take();
        registry_lock(&self.capability).take();
    }
}
enum Transfer {
    Data(Form),
    Native(Arc<ForeignValue>),
}

impl ForeignValue {
    /// Check retirement before inspecting the source root or opening a lease.
    fn active_source(&self, message: &'static str) -> Result<Arc<Evaluation>, SessionError> {
        self.state.upgrade()
            .filter(|state| !state.retired.load(Ordering::SeqCst))
            .ok_or_else(|| wasmtime::Error::msg(message).into())
    }
}

impl Values {
    fn imported(&self, endpoint: &Arc<ForeignValue>) -> Option<OwnedRooted<AnyRef>> {
        registry_lock(&self.imports)
            .iter()
            .find(|entry| Arc::ptr_eq(&entry.source, endpoint))
            .map(|entry| entry.local.clone())
    }

    fn remember_import(&self, endpoint: &Arc<ForeignValue>, value: &SessionValue) -> Result<(), SessionError> {
        if self.depth.load(Ordering::SeqCst) != 0 {
            registry_lock(&self.imports).push(Imported {
                source: endpoint.clone(),
                local: value.object()?.clone(),
            });
        }
        Ok(())
    }
}

impl SessionHost<'_> {
    pub(crate) fn native_values_scope(&self) -> Option<ValuesScope> {
        let state = self.evaluation.as_ref()?.clone();
        state.values.depth.fetch_add(1, Ordering::SeqCst);
        Some(ValuesScope(state))
    }
    pub(crate) fn attach_native_value_service(&self, service: MacroServiceWeak) {
        if let Some(state) = &self.evaluation {
            *registry_lock(&state.value_service) = Some(service);
        }
    }
    fn value_state(&self) -> Result<Arc<Evaluation>, SessionError> {
        self.evaluation
            .clone()
            .filter(|state| !state.retired.load(Ordering::SeqCst))
            .ok_or_else(|| wasmtime::Error::msg("Native value owner has retired").into())
    }
    pub(crate) fn root_value(&mut self, root: &OwnedRooted<AnyRef>) -> Result<SessionValue, SessionError> {
        let mut roots = RootScope::new(&mut self.store);
        let value = Val::from(root.to_rooted(&mut roots));
        own(&mut roots, value, self.identity, &self.handles)
    }
    pub(crate) fn matches_imported_function_root(&mut self, value: &SessionValue, expected: &SessionValue)
        -> Result<bool, SessionError> {
        self.charge_host_work(4)?;
        let Some(endpoint) = self.native_value_endpoint(value)? else { return Ok(false); };
        if endpoint.owner != expected.identity || !matches!(&endpoint.kind, NativeKind::Function { .. }) {
            return Ok(false);
        }
        let _state = endpoint.active_source("Native function source has retired")?;
        let Some(service) = &endpoint.service else { return Ok(false); };
        service.identical_source_function_root(&endpoint.root, expected)
    }
    fn native_value_uid(&mut self, value: &SessionValue) -> Result<i64, SessionError> {
        let runtime = self.runtime;
        let mut roots = RootScope::new(&mut self.store);
        let input = value.val(&mut roots.as_context_mut());
        let mut result = [Val::null_any_ref()];
        runtime.get_func(&mut roots, "identity-uid").unwrap().call_rooted(&mut roots, &[input], &mut result)?;
        let mut integer = [Val::I64(0)];
        runtime.get_func(&mut roots, "long-unbox").unwrap().call_rooted(&mut roots, &result, &mut integer)?;
        Ok(integer[0].unwrap_i64())
    }
    fn existing_native_value(
        &mut self, state: &Arc<Evaluation>, value: &SessionValue,
    ) -> Result<Option<Arc<ForeignValue>>, SessionError> {
        let Ok(root) = value.object() else { return Ok(None); };
        // Scalar data and class constructors have no exported owner identity.
        // Check actual runtime types before asking the UID intrinsic to read it.
        let supported = {
            let runtime = self.runtime;
            let mut roots = RootScope::new(&mut self.store);
            let input = value.val(&mut roots.as_context_mut());
            let Some(object) = root.to_rooted(&mut roots).rooted_struct(&mut roots)? else { return Ok(None); };
            if object.ty(&roots)?.fields().len() == 1 { return Ok(None); }
            let mut result = [Val::I32(0)];
            runtime.get_func(&mut roots, "class-value-is").unwrap().call_rooted(&mut roots, &[input], &mut result)?;
            if result[0].unwrap_i32() != 0 { return Ok(None); }
            runtime.get_func(&mut roots, "closure-value-test").unwrap().call_rooted(&mut roots, &[input], &mut result)?;
            if result[0].unwrap_i32() != 0 { true } else {
                runtime.get_func(&mut roots, "object-same-descriptor").unwrap().call_rooted(&mut roots, &[input, input], &mut result)?;
                if result[0].unwrap_i32() != 0 { true } else {
                    let mut result = [Val::null_any_ref()];
                    runtime.get_func(&mut roots, "object-array-test").unwrap().call_rooted(&mut roots, &[input], &mut result)?;
                    sentinel_tag(&mut roots.as_context_mut(), &result[0])? == Some(runtime_abi::TRUE as u32)
                }
            }
        };
        if !supported { return Ok(None); }
        let uid = self.native_value_uid(value)?;
        self.charge_host_work(1)?;
        let exports = registry_lock(&state.values.exports);
        let Some(candidates) = exports.by_uid.get(&uid) else { return Ok(None); };
        self.charge_host_work(candidates.len() as u64)?;
        for previous in candidates.iter().filter_map(Weak::upgrade) {
            let mut roots = RootScope::new(&mut self.store);
            let first = root.to_rooted(&mut roots);
            let second = previous.root.to_rooted(&mut roots);
            if wasmtime::Rooted::ref_eq(&roots, &first, &second)? { return Ok(Some(previous)); }
        }
        Ok(None)
    }
    fn retain_native_value(
        &mut self,
        state: &Arc<Evaluation>,
        value: &SessionValue,
        kind: NativeKind,
    ) -> Result<Transfer, SessionError> {
        let service = registry_lock(&state.value_service)
            .as_ref()
            .and_then(MacroServiceWeak::upgrade);
        let uid = self.native_value_uid(value)?;
        self.charge_host_work(4)?;
        let endpoint = Arc::new(ForeignValue {
            owner: self.identity,
            state: Arc::downgrade(state),
            service,
            root: value.object()?.clone(),
            uid,
            kind,
        });
        let mut exports = registry_lock(&state.values.exports);
        exports.by_uid.entry(uid).or_default().push(Arc::downgrade(&endpoint));
        // Sweep one bucket per insertion. A fixed frontier makes each cycle
        // finish even while newly assigned UIDs continue arriving. This keeps
        // dead weak entries bounded without a large cleanup charge on a later
        // small request. No strong GC roots are retained by this index.
        if exports.sweep_until.is_none() {
            exports.sweep_until = exports.by_uid.last_key_value().map(|(uid, _)| *uid);
        }
        if let Some(frontier) = exports.sweep_until {
            use std::ops::Bound::{Excluded, Included, Unbounded};
            let start = exports.sweep_cursor.map_or(Unbounded, Excluded);
            let next = exports.by_uid.range((start, Included(frontier))).next().map(|(uid, _)| *uid);
            if let Some(next) = next {
                let bucket = exports.by_uid.get_mut(&next).unwrap();
                self.charge_host_work(bucket.len() as u64 + 1)?;
                bucket.retain(|entry| entry.strong_count() != 0);
                if bucket.is_empty() { exports.by_uid.remove(&next); }
                exports.sweep_cursor = Some(next);
            } else {
                exports.sweep_cursor = None;
                exports.sweep_until = None;
            }
        }
        Ok(Transfer::Native(endpoint))
    }
}

#[cfg(all(test, not(suss_generator)))]
mod tests;
