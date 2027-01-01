use crate::portable_session::gc::*;
use super::*;

impl SessionHost<'_> {
    /// Load source once and preserve the caller's namespace scope. Successful
    /// dependencies remain provided if a later module initializer fails.
    pub fn load_namespace(
        &mut self,
        namespace: &str,
    ) -> Result<Option<SessionValue>, SessionError> {
        let provided = registry_lock(&self.compiler).available_namespaces();
        self.load_namespace_with_provided(namespace, provided, false, None)
    }
    pub fn load_namespace_with_macros(
        &mut self,
        namespace: &str,
        expander: &mut dyn portable::ExpansionHost,
    ) -> Result<Option<SessionValue>, SessionError> {
        let provided = registry_lock(&self.compiler).available_namespaces();
        self.load_namespace_with_provided(namespace, provided, false, Some(expander))
    }
    /// Recompile and initialize a namespace using its existing live cells. When
    /// dependencies is true, reload its reachable dependencies in require order.
    /// The supplied core profile is reprovisioned only by reset, never file reload.
    pub fn reload_namespace(
        &mut self,
        namespace: &str,
        dependencies: bool,
    ) -> Result<Option<SessionValue>, SessionError> {
        self.reload_namespace_using(namespace, dependencies, None)
    }
    pub fn reload_namespace_with_macros(
        &mut self,
        namespace: &str,
        dependencies: bool,
        expander: &mut dyn portable::ExpansionHost,
    ) -> Result<Option<SessionValue>, SessionError> {
        self.reload_namespace_using(namespace, dependencies, Some(expander))
    }
    pub(super) fn reload_namespace_using(
        &mut self,
        namespace: &str,
        dependencies: bool,
        expander: Option<&mut dyn portable::ExpansionHost>,
    ) -> Result<Option<SessionValue>, SessionError> {
        let identity = ModuleIdentity::new(self.phase, namespace).map_err(SessionError::Compile)?;
        if portable::stdlib::binding_library(identity.namespace(), self.phase) {
            return Err(SessionError::Compile(Diagnostic {
                span: 0..0,
                message: "WIT helper libraries are reprovisioned by session reset".into(),
            }));
        }
        if identity.namespace() == "suss.core" {
            return Err(SessionError::Compile(Diagnostic {
                span: 0..0,
                message: "The supplied core profile is reprovisioned by session reset".into(),
            }));
        }
        let provided = registry_lock(&self.compiler).available_namespaces()
            .into_iter()
            .filter(|module| {
                if portable::stdlib::survives_reload(module.namespace()) {
                    true
                } else if dependencies {
                    module.namespace() == "suss.core" || module.phase() != self.phase
                        || portable::stdlib::binding_library(module.namespace(), module.phase())
                } else {
                    *module != identity
                }
            })
            .collect();
        let Some(expander) = expander else {
            return self.load_namespace_with_provided(namespace, provided, true, None);
        };
        expander.refresh_macros(dependencies);
        let result = self.load_namespace_with_provided(namespace, provided, true, Some(&mut *expander));
        expander.refresh_macros(false);
        result
    }
    pub(super) fn load_namespace_with_provided(
        &mut self,
        namespace: &str,
        provided: BTreeSet<ModuleIdentity>,
        reloading: bool,
        expander: Option<&mut dyn portable::ExpansionHost>,
    ) -> Result<Option<SessionValue>, SessionError> {
        let Some(expander) = expander else {
            let environment = registry_lock(&self.compiler).environment.clone();
            let mut plan = portable::modules::prepare_modules(
                namespace, &self.options.source_paths, &environment, self.phase, &provided,
            ).map_err(SessionError::Module)?;
            plan.environment.enter_namespace(self.phase, &self.current_namespace())
                .map_err(SessionError::Compile)?;
            return self.execute_namespace_plan(plan, reloading, |_| Ok(()));
        };
        // Use the same caller suspension, authority/capability selection and
        // declaration journal as source/REPL input. Bare profiles retain their
        // ordinary isolated source compiler, with no hidden native eval host.
        let recorded = expander.helper_revision();
        let (mut plan, preparation) = self.prepare_source_input(expander, |snapshot, host| {
            portable::modules::prepare_modules_with_expander(
                namespace, &snapshot.source_paths, &snapshot.environment,
                snapshot.phase(), &provided, host,
            ).map_err(SessionError::Module)
        })?;
        let mut preparation = Some(preparation);
        let definitions = self.new_definitions(expander, recorded);
        let outcome = (|| {
            plan.environment.enter_namespace(self.phase, &self.current_namespace())
                .map_err(SessionError::Compile)?;
            self.execute_namespace_plan(plan, reloading, |session| {
                session.finish_source_input(preparation.take().expect("source preparation"), expander, true)
            })
        })();
        let cleanup = match preparation {
            Some(preparation) => self.finish_source_input(preparation, expander, false),
            None => Ok(()),
        };
        self.settle_definitions(expander, definitions, outcome.is_err())?;
        match outcome { Err(error) => Err(error), Ok(value) => { cleanup?; Ok(value) } }
    }
    pub(super) fn execute_namespace_plan(
        &mut self, plan: portable::modules::ModulePlan, reloading: bool,
        on_link: impl FnOnce(&mut Self) -> Result<(), SessionError>,
    ) -> Result<Option<SessionValue>, SessionError> {
        self.budget()?;
        let bytes: Vec<_> = plan.modules.iter().map(|module| module.wasm.as_slice()).collect();
        let instances = self.install(&bytes, plan.environment, &plan.cells)?;
        if reloading {
            // Preparation/linking failed without changing loaded identities.
            // After linking, every selected unit must initialize successfully
            // before it can be considered loaded again. Prefix effects remain.
            for module in &plan.modules {
                let mut code = registry_lock(&self.compiler);
                code.provided.remove(&module.identity);
                code.inline_namespaces.remove(&module.identity);
            }
        }
        // Finish journals and release compiler operations before dependency
        // initializers or Runtime code can wait on another compilation thread.
        on_link(self)?;
        self.initialize_modules(plan.modules, instances)
    }
    pub(super) fn initialize_modules(
        &mut self,
        modules: Vec<PreparedModule>,
        instances: Vec<Instance>,
    ) -> Result<Option<SessionValue>, SessionError> {
        let mut result = None;
        for (module, instance) in modules.into_iter().zip(instances) {
            let namespace = module.identity.namespace().to_owned();
            self.module_progress.running = Some(namespace.clone());
            let value = self.eval_instance(instance, false)?;
            self.module_progress.running = None;
            self.module_progress.finished.insert(namespace);
            registry_lock(&self.compiler).provided.insert(module.identity);
            result = Some(value);
        }
        Ok(result)
    }
    pub(crate) fn invoke_compiler_root(&mut self, function: &CompilerRoot,
        arguments: &[&SessionValue]) -> Result<SessionValue, SessionError> {
        let function = function.value(self)?;
        self.invoke(&function, arguments)
    }
    pub(crate) fn data_core_root(&mut self, name: &str) -> Result<SessionValue, SessionError> {
        self.charge_host_work(name.len() as u64 + 1)?;
        let global = registry_lock(&self.compiler).environment.resolve(self.phase,
            &suss_reader::Symbol::namespaced("suss.core", name), 0..0)
            .map_err(SessionError::Compile)?.global().clone();
        self.binding_root_value(&global)
    }
    pub(crate) fn data_core_value(&mut self, name: &str) -> Result<SessionValue, SessionError> {
        self.charge_host_work(name.len() as u64 + 1)?;
        let global = registry_lock(&self.compiler).environment.resolve(self.phase,
            &suss_reader::Symbol::namespaced("suss.core", name), 0..0)
            .map_err(SessionError::Compile)?.global().clone();
        let cell = registry_lock(&self.compiler).cells.get(&global).copied()
            .ok_or_else(|| wasmtime::Error::msg("Missing core callback binding"))?;
        let mut roots = RootScope::new(&mut self.store);
        let read = self.runtime.get_func(&mut roots, "binding-read").expect("runtime binding read");
        let cell = cell.get(&mut roots).to_rooted(&mut roots)?;
        call(&mut roots, self.runtime, read, &[cell], self.identity, &self.handles)
    }
    pub(crate) fn data_static(&mut self, constructor: &SessionValue, name: &str)
        -> Result<SessionValue, SessionError> {
        self.check(constructor)?;
        let name = self.data_scalar(&portable::hir::Literal::String(name.encode_utf16().collect()))?;
        let mut roots = RootScope::new(&mut self.store);
        let get = self.runtime.get_func(&mut roots, "named-property-get").unwrap();
        let args = [constructor.val(&mut roots.as_context_mut()), name.val(&mut roots.as_context_mut())];
        call(&mut roots, self.runtime, get, &args, self.identity, &self.handles)
    }
    pub(crate) fn data_object_method(&mut self, constructor: &SessionValue, name: &str)
        -> Result<SessionValue, SessionError> {
        let descriptor = self.data_descriptor(constructor, true)?;
        let name = self.data_scalar(&portable::hir::Literal::String(name.encode_utf16().collect()))?;
        let mut roots = RootScope::new(&mut self.store);
        let key = self.runtime.get_func(&mut roots, "object-method-key").unwrap();
        let args = [descriptor.val(&mut roots.as_context_mut()), name.val(&mut roots.as_context_mut())];
        let key = call(&mut roots, self.runtime, key, &args, self.identity, &self.handles)?;
        let get = self.runtime.get_func(&mut roots, "protocol-method-get").unwrap();
        let args = [descriptor.val(&mut roots.as_context_mut()), key.val(&mut roots.as_context_mut())];
        call(&mut roots, self.runtime, get, &args, self.identity, &self.handles)
    }
    pub(crate) fn data_language_error(&mut self, message: &SessionValue) -> Result<SessionValue, SessionError> {
        self.check(message)?;
        self.charge_host_work(1)?;
        let mut scope = RootScope::new(&mut self.store);
        let function = self.runtime.get_func(&mut scope, "language-error-new")
            .ok_or_else(|| wasmtime::Error::msg("Missing language error constructor"))?;
        let message = message.val(&mut scope.as_context_mut());
        call(&mut scope, self.runtime, function, &[message], self.identity, &self.handles)
    }
    /// Allocate compiler data scalars through the shared runtime without compiling
    /// source, replaying initializers or adding resident fragments.
    pub(crate) fn data_scalar(
        &mut self,
        literal: &portable::hir::Literal,
    ) -> Result<SessionValue, SessionError> {
        use portable::hir::Literal;
        let ratio = if let Literal::Ratio { negative, numerator, denominator } = literal {
            let numerator = self.data_scalar(&Literal::BigInt { negative: *negative, limbs: numerator.clone(), big_integer: false })?;
            let denominator = self.data_scalar(&Literal::BigInt { negative: false, limbs: denominator.clone(), big_integer: false })?;
            Some((numerator, denominator))
        } else { None };
        let decimal = if let Literal::Decimal { negative, unscaled, .. } = literal {
            Some(self.data_scalar(&Literal::BigInt { negative: *negative, limbs: unscaled.clone(), big_integer: true })?)
        } else { None };
        self.budget()?;
        let interrupt = self.host_work_interrupt();
        let mut scope = RootScope::new(&mut self.store);
        match literal {
            Literal::Undefined => Err(SessionError::Host(wasmtime::Error::msg(
                "Compiler data has no undefined source literal",
            ))),
            Literal::Nil => own(&mut scope, Val::AnyRef(None), self.identity, &self.handles),
            Literal::Bool(value) => {
                let name = if *value { "sentinel-true" } else { "sentinel-false" };
                let value = self
                    .runtime
                    .get_global(&mut scope, name)
                    .expect("shared runtime boolean")
                    .get(&mut scope).to_rooted(&mut scope)?;
                own(&mut scope, value, self.identity, &self.handles)
            }
            Literal::Number(value) | Literal::ObjectNumber(value) => {
                let function = self
                    .runtime
                    .get_func(&mut scope, "number-box")
                    .expect("shared runtime number constructor");
                call(
                    &mut scope,
                    self.runtime,
                    function,
                    &[Val::F64(value.to_bits())],
                    self.identity,
                    &self.handles,
                )
            }
            Literal::Long(value) => {
                let function = self
                    .runtime
                    .get_func(&mut scope, "long-box")
                    .expect("shared runtime long constructor");
                call(
                    &mut scope,
                    self.runtime,
                    function,
                    &[Val::I64(*value)],
                    self.identity,
                    &self.handles,
                )
            }
            Literal::Ratio { .. } => {
                let (numerator, denominator) = ratio.expect("prebuilt Ratio children");
                let arguments = [Val::from(numerator.object()?.to_rooted(&mut scope)),
                    Val::from(denominator.object()?.to_rooted(&mut scope))];
                let function = self.runtime.get_func(&mut scope, "ratio-literal").expect("Ratio literal constructor");
                call(&mut scope, self.runtime, function, &arguments, self.identity, &self.handles)
            }
            Literal::Decimal { scale, .. } => {
                let unscaled = decimal.expect("prebuilt Decimal child");
                let argument = Val::from(unscaled.object()?.to_rooted(&mut scope));
                let function = self.runtime.get_func(&mut scope, "decimal-literal").expect("Decimal literal constructor");
                call(&mut scope, self.runtime, function, &[argument, Val::I32(*scale)], self.identity, &self.handles)
            }
            Literal::BigInt { negative, limbs, big_integer } => {
                let length = i32::try_from(limbs.len()).map_err(|_| SessionError::Host(wasmtime::Error::msg("Compiler data BigInt exceeds runtime length")))?;
                let allocate = self.runtime.get_func(&mut scope, "bigint-limbs-new").expect("BigInt limb allocator");
                let value = call(&mut scope, self.runtime, allocate, &[Val::I32(length)], self.identity, &self.handles)?;
                let array = value.object()?.to_rooted(&mut scope).rooted_array(&mut scope)?.expect("BigInt magnitude array");
                for (index, limb) in limbs.iter().enumerate() {
                    Self::consume_host_work(scope.as_context_mut(), 1, &interrupt)?;
                    array.set(&mut scope, index as u32, Val::I32(*limb as i32))?;
                }
                let sign = if limbs.is_empty() { 0 } else if *negative { -1 } else { 1 };
                let construct = self.runtime.get_func(&mut scope, "bigint-new").expect("BigInt constructor");
                let argument = Val::from(value.object()?.to_rooted(&mut scope));
                let result = call(&mut scope, self.runtime, construct, &[Val::I32(sign), argument, Val::I32(length)], self.identity, &self.handles)?;
                if *big_integer {
                    let convert = self.runtime.get_func(&mut scope, "integer-biginteger").expect("BigInteger constructor");
                    let argument = Val::from(result.object()?.to_rooted(&mut scope));
                    call(&mut scope, self.runtime, convert, &[argument], self.identity, &self.handles)
                } else { Ok(result) }
            }
            Literal::String(units) => {
                let length = i32::try_from(units.len()).map_err(|_| {
                    SessionError::Host(wasmtime::Error::msg(
                        "Compiler data string exceeds runtime length",
                    ))
                })?;
                let function = self
                    .runtime
                    .get_func(&mut scope, "string-new")
                    .expect("shared runtime string constructor");
                let value = call(
                    &mut scope,
                    self.runtime,
                    function,
                    &[Val::I32(length)],
                    self.identity,
                    &self.handles,
                )?;
                let array = value
                    .object()?
                    .to_rooted(&mut scope)
                    .rooted_array(&mut scope)?
                    .expect("runtime string is a UTF-16 array");
                for (index, unit) in units.iter().enumerate() {
                    Self::consume_host_work(scope.as_context_mut(), 1, &interrupt)?;
                    array.set(&mut scope, index as u32, Val::I32(i32::from(*unit)))?;
                }
                Ok(value)
            }
        }
    }
}
