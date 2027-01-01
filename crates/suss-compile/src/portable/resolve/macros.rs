use super::*;

impl Environment {
    /// Macro catalogs describe functions in the isolated host, never Runtime cells.
    pub fn declare_macro_exports(
        &mut self,
        phase: Phase,
        namespace: &str,
        names: &[String],
    ) -> Result<(), Diagnostic> {
        valid_namespace(namespace)?;
        for name in names {
            valid_name(name)?;
        }
        let namespace = canonical(namespace);
        self.record_publication(|| publication::Change::MacroExports(phase, namespace.into(), names.to_vec()));
        self.macro_namespaces.insert((phase, namespace.into()));
        self.macro_exports
            .retain(|(p, ns, _)| *p != phase || ns != namespace);
        self.macro_exports.extend(
            names
                .iter()
                .map(|name| (phase, namespace.into(), name.clone())),
        );
        Ok(())
    }
    pub fn macro_alias(
        &mut self,
        phase: Phase,
        alias: &str,
        namespace: &str,
    ) -> Result<(), Diagnostic> {
        valid_namespace(alias)?;
        if matches!(alias, "suss.core" | "cljs.core") {
            return Err(error("Canonical core namespaces cannot be aliased away"));
        }
        valid_namespace(namespace)?;
        let namespace = canonical(namespace);
        if !self.macro_namespaces.contains(&(phase, namespace.into())) {
            return Err(error(format!("Unknown macro namespace {namespace}")));
        }
        if self.macro_namespaces.contains(&(phase, alias.into())) && alias != namespace {
            return Err(error(format!("Ambiguous macro namespace alias {alias}")));
        }
        let scope = self.scope_mut(phase);
        if scope
            .macro_aliases
            .get(alias)
            .is_some_and(|old| old != namespace)
        {
            return Err(error(format!("Ambiguous macro namespace alias {alias}")));
        }
        scope.macro_aliases.insert(alias.into(), namespace.into());
        self.record_scope_publication(phase, || publication::ScopeChange::Alias(alias.into(), namespace.into(), true));
        Ok(())
    }
    pub fn macro_refer(
        &mut self,
        phase: Phase,
        local: &str,
        namespace: &str,
        name: &str,
    ) -> Result<(), Diagnostic> {
        self.macro_refer_with_role(phase, local, namespace, name, local != name)
    }
    pub(crate) fn macro_refer_with_role(
        &mut self,
        phase: Phase,
        local: &str,
        namespace: &str,
        name: &str,
        renamed: bool,
    ) -> Result<(), Diagnostic> {
        valid_name(local)?;
        let namespace = canonical(namespace);
        if !self
            .macro_exports
            .contains(&(phase, namespace.into(), name.into()))
        {
            return Err(error(format!("Unknown macro binding {namespace}/{name}")));
        }
        if self.keeps_own(phase, local, (namespace, name)) { return Ok(()); }
        let target = (namespace.to_owned(), name.to_owned());
        self.scope_mut(phase).refer_macro(local, target.clone(), renamed);
        self.record_scope_publication(phase, || publication::ScopeChange::MacroRefer(local.into(), target, renamed));
        Ok(())
    }
    /// A namespace's own definition replaces what it referred under that name.
    pub(crate) fn replace_refer(&mut self, phase: Phase, namespace: &str, name: &str) {
        let namespace = canonical(namespace);
        let Some(scope) = self.scopes.get(&(phase, namespace.to_owned())) else { return };
        let other = |owner: &str, target: &str| owner != namespace || target != name;
        if !scope.refers.get(name).is_some_and(|global| other(&global.namespace, &global.name))
            && !scope.macro_refers.get(name).is_some_and(|(owner, target)| other(owner, target)) { return; }
        self.source_changed();
        self.scopes.get_mut(&(phase, namespace.to_owned())).expect("the scope above").unrefer(name);
        self.record_publication(|| publication::Change::Scope(phase, namespace.to_owned(), publication::ScopeChange::Unrefer(name.into())));
    }
    /// Referring a name that the namespace itself defines leaves it as it is.
    pub(super) fn keeps_own(&self, phase: Phase, local: &str, target: (&str, &str)) -> bool {
        let namespace = &self.scope(phase).namespace;
        if (namespace.as_str(), local) == target { return false; }
        self.bindings.contains_key(&Global { phase, namespace: namespace.as_str().into(), name: local.into() })
            || self.macro_exports.contains(&(phase, namespace.clone(), local.to_owned()))
    }
    pub fn resolve_source_macro(&self, phase: Phase, symbol: &Symbol) -> Option<(String, String)> {
        let scope = self.scope(phase);
        let target = if let Some(namespace) = &symbol.namespace {
            (
                symbol_namespace(
                    scope
                        .macro_aliases
                        .get(namespace)
                        .or_else(|| scope.aliases.get(namespace)),
                    namespace,
                )
                .into(),
                symbol.name.clone(),
            )
        } else if let Some(target) = scope.macro_refers.get(&symbol.name) {
            target.clone()
        } else if phase == Phase::Macro
            && let Some(target) = scope.refers.get(&symbol.name)
        {
            // Ordinary dependencies of compiled macro source live in this same
            // phase. Only a real registered macro export can pass the check below.
            (target.namespace.to_string(), target.name.to_string())
        } else {
            (scope.namespace.clone(), symbol.name.clone())
        };
        self.macro_exports
            .contains(&(phase, target.0.clone(), target.1.clone()))
            .then_some(target)
    }
    /// Identify a bounded core macro before its complete source bootstrap exists.
    /// This supplies no runtime binding/value: excluded, shadowed or non-core
    /// names continue through ordinary lookup and its diagnostics.
    pub fn resolves_bootstrap_name(&self, phase: Phase, symbol: &Symbol, name: &str) -> bool {
        let scope = self.scope(phase);
        if let Some(namespace) = &symbol.namespace {
            return symbol_namespace(scope.aliases.get(namespace), namespace) == "suss.core"
                && symbol.name == name;
        }
        if let Some(target) = scope.refers.get(&symbol.name) {
            return &*target.namespace == "suss.core" && &*target.name == name;
        }
        let own = Global {
            phase,
            namespace: scope.namespace.as_str().into(),
            name: symbol.name.as_str().into(),
        };
        symbol.name == name
            && !scope.excluded_core.contains(name)
            && !self.is_missing(&own)
            && !self.owns(&own)
    }
    pub(crate) fn macro_var_candidates(&self, phase: Phase, symbol: &Symbol) -> Vec<Global> {
        let scope = self.scope(phase);
        let global = |namespace: &str, name: &str| Global { phase, namespace: canonical(namespace).into(), name: name.into() };
        if let Some((namespace, name)) = self.resolve_source_macro(phase, symbol) {
            return vec![global(&namespace, &name)];
        }
        if let Some(namespace) = &symbol.namespace {
            let namespace = symbol_namespace(scope.macro_aliases.get(namespace).or_else(|| scope.aliases.get(namespace)), namespace);
            return vec![global(namespace, &symbol.name)];
        }
        let mut candidates = vec![global(&scope.namespace, &symbol.name)];
        if self.resolves_bootstrap_name(phase, symbol, &symbol.name) && scope.namespace != "suss.core" {
            candidates.push(global("suss.core", &symbol.name));
        }
        candidates
    }
    /// Names `resolve` finds as `namespace`'s own bindings in `phase`, the
    /// declarations runtime namespaces publish (#309).
    pub(crate) fn declared_names(&self, phase: Phase, namespace: &str) -> BTreeSet<String> {
        self.declared_globals(phase, namespace).map(|global| global.name.to_string()).collect()
    }
    pub(crate) fn declared_globals<'a>(&'a self, phase: Phase, namespace: &'a str)
        -> impl Iterator<Item = &'a Global> + 'a {
        let start = Global { phase, namespace: namespace.into(), name: "".into() };
        self.bindings
            .range(start..)
            .take_while(move |(global, _)| global.phase == phase && &*global.namespace == namespace)
            .filter(|(_, binding)| !matches!(binding, Binding::InternalCell(_) | Binding::ReaderCell(_)))
            .map(|(global, _)| global)
    }
    /// Whether `resolve` finds `name` as one of `namespace`'s own bindings.
    pub(crate) fn declares(&self, phase: Phase, namespace: &str, name: &str) -> bool {
        self.declared_global(phase, namespace, name).is_some()
    }
    pub(crate) fn declared_global(&self, phase: Phase, namespace: &str, name: &str) -> Option<&Global> {
        let global = Global { phase, namespace: namespace.into(), name: name.into() };
        self.bindings.get_key_value(&global)
            .filter(|(_, binding)| !matches!(binding, Binding::InternalCell(_) | Binding::ReaderCell(_)))
            .map(|(identity, _)| identity)
    }
    /// The bounded bootstrap macro lookup is separate from ordinary var lookup:
    /// lexical locals (handled by HIR) hide macros. User runtime definitions also
    /// hide automatic core bootstrap macros, as observed in the pinned compiler.
    /// General compiled macro imports/expansion remain a later integration.
    pub fn resolve_bootstrap_macro(&self, phase: Phase, symbol: &Symbol) -> Option<Binding> {
        let scope = self.scope(phase);
        if symbol.namespace.is_none() && self.meanings.is_some()
            && self.is_missing(&Global { phase, namespace: scope.namespace.as_str().into(), name: symbol.name.as_str().into() }) { return None; }
        let name = if let Some(namespace) = &symbol.namespace {
            (symbol_namespace(scope.aliases.get(namespace), namespace) == "suss.core"
                && BOOTSTRAP_MACROS.contains(&symbol.name.as_str()))
            .then_some(symbol.name.as_str())
        } else if let Some(global) = scope.refers.get(&symbol.name) {
            // Another namespace's function owns its name here.
            (&*global.namespace == "suss.core" && BOOTSTRAP_MACROS.contains(&&*global.name)).then_some(&*global.name)
        } else {
            (BOOTSTRAP_MACROS.contains(&symbol.name.as_str()) && !scope.excluded_core.contains(&symbol.name))
            .then_some(symbol.name.as_str())
        }?;
        if name == "imul" && scope.namespace != "suss.core" {
            return None;
        }
        // A new runtime definition hides these automatic core bootstrap macros;
        // explicit core qualification remains independent of that user var.
        if symbol.namespace.is_none()
            && scope.namespace != "suss.core"
            && matches!(
                name,
                "implements?"
                    | "array"
                    | "make-array"
                    | "alength"
                    | "aget"
                    | "aset"
                    | "<"
                    | "<="
                    | ">"
                    | ">="
                    | "=="
                    | "when"
                    | "when-not"
                    | "if-not"
                    | "if-let"
                    | "and"
                    | "or"
                    | "cond"
                    | "case"
                    | "selector"
                    | "declare"
                    | "caching-hash"
                    | "->"
                    | "as->"
                    | "zero?"
                    | "pos?"
                    | "neg?"
                    | "inc"
                    | "dec"
                    | "int"
                    | "bit-and"
                    | "bit-or"
                    | "bit-xor"
                    | "bit-and-not"
                    | "bit-not"
                    | "bit-clear"
                    | "bit-flip"
                    | "bit-set"
                    | "bit-test"
                    | "bit-shift-left"
                    | "bit-shift-right"
                    | "unsigned-bit-shift-right"
                    | "bit-shift-right-zero-fill"
            )
            && self.owns(&Global {
                phase,
                namespace: scope.namespace.as_str().into(),
                name: symbol.name.as_str().into(),
            })
        {
            return None;
        }
        let global = Global {
            phase,
            namespace: "suss.core".into(),
            name: name.into(),
        };
        Some(if let Some(operation) = ControlForm::from_name(name) {
            Binding::BootstrapControl { global, operation }
        } else if let Some(operation) = Bitwise::from_name(name) {
            Binding::BootstrapBitwise { global, operation }
        } else if let Some(operation) = match name {
            "<" => Some(Comparison::Less),
            "<=" => Some(Comparison::LessEqual),
            ">" => Some(Comparison::Greater),
            ">=" => Some(Comparison::GreaterEqual),
            "==" => Some(Comparison::StrictEqual),
            _ => None,
        } {
            Binding::BootstrapComparison { global, operation }
        } else if let Some(operation) = match name {
            "array" => Some(ArrayOperation::Literal),
            "make-array" => Some(ArrayOperation::Make),
            "alength" => Some(ArrayOperation::Length),
            "aget" => Some(ArrayOperation::Get),
            "aset" => Some(ArrayOperation::Set),
            _ => None,
        } {
            Binding::BootstrapArray { global, operation }
        } else if name == "let" || name == "letfn" {
            Binding::BootstrapLet(global)
        } else if name == "loop" {
            Binding::BootstrapLoop(global.clone())
        } else if name == "fn" {
            Binding::BootstrapFn(global)
        } else if name == "defonce" {
            Binding::BootstrapDefonce(global)
        } else if name == "binding" || name == "with-redefs" {
            Binding::BootstrapBinding(global)
        } else {
            Binding::Nominal {
                global,
                form: match name {
                    "deftype" => NominalForm::Deftype,
                    "deftype*" => NominalForm::DeftypeInternal,
                    "defrecord*" => NominalForm::DefrecordInternal,
                    "defprotocol" => NominalForm::Defprotocol,
                    "instance?" => NominalForm::Instance,
                    "satisfies?" => NominalForm::Satisfies,
                    "implements?" => NominalForm::Implements,
                    "resolved-form*" => NominalForm::ResolvedForm,
                    _ => NominalForm::ExtendType,
                },
            }
        })
    }
}
