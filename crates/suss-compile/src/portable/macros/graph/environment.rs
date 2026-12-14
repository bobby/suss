use super::*;

impl<'a, 'store> AnalysisGraph<'a, 'store> {
    pub(super) fn depth(depth: usize) -> Result<()> {
        let _ = depth;
        Ok(())
    }
    pub(super) fn context(&mut self, context: portable::AnalysisContext) -> Result<Value> {
        self.keyword(match context {
            portable::AnalysisContext::Statement => "statement",
            portable::AnalysisContext::Expression => "expr",
            portable::AnalysisContext::Return => "return",
        })
    }
    /// Clojure Compiler.eval supplies nil at top level and a Symbol-keyed
    /// lexical environment inside a compiled body. Explicit Suss compiler
    /// catalog requests retain their separate graph interface.
    pub(crate) fn native_evaluation_locals(
        &mut self, context: portable::ExpansionContext<'_>,
    ) -> Result<SessionValue> {
        // Initializer ASTs retain real source locals and namespace membership,
        // without recursively importing every unrelated global definition.
        // Full compiler catalogs remain an explicit, separate projection.
        let mut projection = AnalysisGraph::new(self.bridge, &mut *self.session);
        projection.native_namespace_membership = true;
        projection.native_local_values(context)
    }
    pub(super) fn native_local_values(
        &mut self, context: portable::ExpansionContext<'_>,
    ) -> Result<SessionValue> {
        self.charge(context.locals.len().saturating_add(context.fields.len()))?;
        let root = if context.locals.is_empty() && context.fields.is_empty() {
            self.scalar(Literal::Nil)?
        } else {
            let mut entries = BTreeMap::new();
            for (name, field) in context.fields {
                self.charge(name.len().saturating_add(1))?;
                entries.insert(name.clone(), self.field(field, 1)?);
            }
            for (name, local) in context.locals {
                self.charge(name.len().saturating_add(1))?;
                entries.insert(name.clone(), self.local(local, 1)?);
            }
            let entries = entries.into_iter().map(|(name, value)| {
                Ok((self.symbol(&name)?, value))
            }).collect::<Result<Vec<_>>>()?;
            self.map_values(entries)?
        };
        self.materialize(root)
    }
    pub fn expansion(&mut self, context: portable::ExpansionContext<'_>) -> Result<SessionValue> {
        self.expansion_catalog(context, false, false)
    }
    /// Explicit compiler-helper transport; ordinary macros keep the existing
    /// graph schema/work. Full catalogs use the same guarded recipe builder.
    pub fn expansion_with_compiler_catalog(
        &mut self,
        context: portable::ExpansionContext<'_>,
    ) -> Result<SessionValue> {
        self.expansion_catalog(context, true, false)
    }
    /// Explicit record-helper resolution projection; excludes ASTs and var
    /// records while retaining genuine namespace membership and scope facts.
    pub fn expansion_with_record_catalog(
        &mut self,
        context: portable::ExpansionContext<'_>,
    ) -> Result<SessionValue> {
        self.expansion_catalog(context, true, true)
    }
    pub(super) fn expansion_catalog(
        &mut self,
        context: portable::ExpansionContext<'_>,
        include_compiler: bool,
        record_bindings: bool,
    ) -> Result<SessionValue> {
        let catalog = context.resolution_catalog();
        let mut root = if record_bindings {
            let snapshot = self.namespace_membership(context.namespace_snapshot)?;
            let live = self.namespace_membership(&catalog)?;
            let projection = self.keyword("record-bindings")?;
            self.map(vec![
                ("ns", snapshot),
                ("suss/catalog", live),
                ("suss/projection", projection),
            ])?
        } else {
            self.environment(
                context.namespace_snapshot,
                &catalog,
                context.locals,
                context.fields,
                context.function_scopes,
                context.context,
                0,
            )?
        };
        if include_compiler {
            let compiler = portable::compiler_facts::CompilerNamespaceCatalog::capture(
                context.environment,
                context.phase,
            );
            let mut namespaces = Vec::new();
            for (name, revision) in &compiler.namespaces {
                let value = match revision {
                    Some(revision) if record_bindings => self.namespace_membership(revision)?,
                    Some(revision) => self.namespace(revision, 1)?,
                    None => self.scalar(Literal::Nil)?,
                };
                namespaces.push((self.symbol(name)?, value));
            }
            let namespaces = self.map_values(namespaces)?;
            let mut protocols = Vec::new();
            let mut protocol_identity_names = Vec::new();
            // Faithful lookup projection of the same phase-filtered protocol
            // identities. Helpers use local keys without rebuilding an index
            // inside each macro invocation. Metadata never supplies identity.
            let mut protocol_globals_by_namespace =
                std::collections::BTreeMap::<String, Vec<(Value, Value)>>::new();
            let mut protocol_names = std::collections::BTreeSet::new();
            for (global, methods) in &context.environment.protocols {
                if global.phase() != context.phase {
                    continue;
                }
                self.charge(global.name().len().saturating_add(global.namespace().len()).saturating_add(1))?;
                protocol_names.insert(global.name().to_owned());
                if record_bindings {
                    protocol_identity_names.push(format!("{}/{}", global.namespace(), global.name()));
                    continue;
                }
                let mut signatures = Vec::new();
                for method in methods {
                    let arities = method
                        .signatures
                        .iter()
                        .map(|(arity, _)| self.number(*arity))
                        .collect::<Result<Vec<_>>>()?;
                    signatures.push((self.symbol(&method.name)?, self.vector(&arities)?));
                }
                let signatures = self.map_values(signatures)?;
                let identity = self.symbol(&format!("{}/{}", global.namespace(), global.name()))?;
                let local = self.symbol(global.name())?;
                protocol_globals_by_namespace
                    .entry(global.namespace().to_owned())
                    .or_default()
                    .push((local, identity));
                protocols.push((identity, signatures));
            }
            let protocols = if record_bindings {
                let mut names = protocol_identity_names.iter().map(String::as_str).collect::<Vec<_>>();
                self.name_index(&mut names)?
            } else {
                self.map_values(protocols)?
            };
            let mut protocol_namespaces = Vec::new();
            for (namespace, globals) in protocol_globals_by_namespace {
                let namespace = self.text(&namespace)?;
                let globals = self.map_values(globals)?;
                protocol_namespaces.push((namespace, globals));
            }
            let protocol_globals_by_namespace = if record_bindings {
                protocols
            } else {
                self.map_values(protocol_namespaces)?
            };
            // Resolve candidate names using the actual compiler scope. Preserve
            // refers/own/exclusions/core precedence; no metadata or signature
            // entry is treated as a resolved binding.
            let mut unqualified_protocol_bindings = Vec::new();
            let mut indexed_bindings = BTreeMap::new();
            for name in protocol_names {
                let local = suss_reader::Symbol::new(&name);
                if let Ok(portable::resolve::Binding::Cell(global)) =
                    context.environment.resolve(context.phase, &local, 0..0)
                {
                    let identity =
                        self.symbol(&format!("{}/{}", global.namespace(), global.name()))?;
                    if record_bindings {
                        indexed_bindings.insert(name, identity);
                    } else {
                        let local = self.symbol(&name)?;
                        unqualified_protocol_bindings.push((local, identity));
                    }
                }
            }
            let unqualified_protocol_bindings = if record_bindings {
                self.charge(indexed_bindings.len().saturating_mul(2))?;
                let mut names = indexed_bindings.keys().map(String::as_str).collect::<Vec<_>>();
                let index = self.name_index(&mut names)?;
                let mut values = Vec::with_capacity(names.len());
                for name in names {
                    self.charge(name.len().saturating_add(1).saturating_mul(
                        (indexed_bindings.len().max(1).ilog2() as usize).saturating_add(1)))?;
                    values.push(indexed_bindings[name]);
                }
                let values = self.vector(&values)?;
                self.vector(&[index, values])?
            } else {
                self.map_values(unqualified_protocol_bindings)?
            };
            let mut native_interfaces = Vec::new();
            for fact in &compiler.native_interfaces {
                let global = self.symbol(&format!(
                    "{}/{}",
                    fact.global.namespace(),
                    fact.global.name()
                ))?;
                let phase = self.keyword(match fact.global.phase() {
                    portable::resolve::Phase::Runtime => "runtime",
                    portable::resolve::Phase::Macro => "macro",
                })?;
                let binding_kind = self.keyword("environment-core")?;
                let export = self.text(fact.export)?;
                let extension_kind = self.keyword(match fact.kind {
                    portable::compiler_facts::NativeInterfaceKind::NativeObject => "native-object",
                })?;
                let value = self.map(vec![
                    ("global", global),
                    ("phase", phase),
                    ("binding-kind", binding_kind),
                    ("export", export),
                    ("extension-kind", extension_kind),
                ])?;
                native_interfaces.push((global, value));
            }
            let native_interfaces = self.map_values(native_interfaces)?;
            let phase = self.keyword(match compiler.phase {
                portable::resolve::Phase::Runtime => "runtime",
                portable::resolve::Phase::Macro => "macro",
            })?;
            let current = self.symbol(&compiler.current)?;
            let compiler = self.map(vec![
                ("phase", phase),
                ("current", current),
                ("namespaces", namespaces),
                (if record_bindings { "suss/protocol-binding-index" } else { "protocol-signatures" }, protocols),
                (
                    "protocol-globals-by-namespace",
                    protocol_globals_by_namespace,
                ),
                (
                    "unqualified-protocol-bindings",
                    unqualified_protocol_bindings,
                ),
                ("native-interfaces", native_interfaces),
            ])?;
            let key = self.keyword("suss/compiler-catalog")?;
            let mut entries = match self.recipes[root].as_ref().expect("environment map recipe") {
                Recipe::Map(entries) => entries.clone(),
                _ => unreachable!("environment recipe is a map"),
            };
            entries.push((key, compiler));
            root = self.map_values(entries)?;
        }
        self.materialize(root)
    }
    pub(super) fn environment(
        &mut self,
        namespace: &Arc<SourceNamespace>,
        catalog: &Arc<SourceNamespace>,
        locals: &HashMap<String, LocalBinding>,
        fields: &HashMap<String, FieldBinding>,
        scopes: &[Arc<FunctionScope>],
        context: portable::AnalysisContext,
        depth: usize,
    ) -> Result<Value> {
        self.environment_record(namespace, catalog, locals, fields, scopes, context, depth)
    }
    pub(super) fn environment_record(
        &mut self,
        namespace: &Arc<SourceNamespace>,
        catalog: &Arc<SourceNamespace>,
        locals: &HashMap<String, LocalBinding>,
        fields: &HashMap<String, FieldBinding>,
        scopes: &[Arc<FunctionScope>],
        context: portable::AnalysisContext,
        depth: usize,
    ) -> Result<Value> {
        Self::depth(depth)?;
        let context = self.context(context)?;
        let namespace = self.namespace(namespace, depth + 1)?;
        let catalog = self.namespace(catalog, depth + 1)?;
        let mut entries = BTreeMap::new();
        for (name, field) in fields.iter().collect::<BTreeMap<_, _>>() {
            entries.insert(name.clone(), self.field(field, depth + 1)?);
        }
        for (name, local) in locals.iter().collect::<BTreeMap<_, _>>() {
            entries.insert(name.clone(), self.local(local, depth + 1)?);
        }
        let entries = entries
            .into_iter()
            .map(|(name, value)| Ok((self.symbol(&name)?, value)))
            .collect::<Result<Vec<_>>>()?;
        let locals = self.map_values(entries)?;
        let scopes = scopes
            .iter()
            .map(|scope| self.scope(scope, depth + 1))
            .collect::<Result<Vec<_>>>()?;
        let scopes = self.vector(&scopes)?;
        field_map!(self; [
            ("context", context),
            ("ns", namespace),
            ("suss/catalog", catalog),
            ("locals", locals),
            ("fn-scope", scopes),
        ])
    }
    pub(super) fn name_index(&mut self, names: &mut [&str]) -> Result<Value> {
        self.charge(names.len())?;
        let mut scratch = names.to_vec();
        sort_binding_names(names, &mut scratch, &mut |work| self.charge(work))?;
        // One owned string avoids a guest allocation for every name. Explicit
        // UTF-16 boundaries preserve empty names and every delimiter verbatim.
        let mut text = Vec::new();
        let mut offsets = Vec::with_capacity(names.len().saturating_add(1));
        for name in names.iter().copied() {
            self.charge(name.len().saturating_add(1))?;
            offsets.push(i64::try_from(text.len()).map_err(|_| SessionError::Host(
                wasmtime::Error::msg("Binding index offset exceeds a signed long")))?);
            text.extend(name.encode_utf16());
        }
        offsets.push(i64::try_from(text.len()).map_err(|_| SessionError::Host(
            wasmtime::Error::msg("Binding index offset exceeds a signed long")))?);
        let text = self.scalar(Literal::String(text))?;
        // Offsets are generated transport data, not source forms. Building one
        // typed vector avoids raw-key planning and interning each numeric offset.
        // Its scalar construction and canonical vector storage remain metered.
        let offsets = self.recipe(Recipe::LongVector(offsets))?;
        self.vector(&[text, offsets])

    }
    pub(super) fn namespace_membership(&mut self, namespace: &SourceNamespace) -> Result<Value> {
        let name = self.symbol(&namespace.namespace)?;
        let mut aliases = Vec::new();
        for (alias, target) in &namespace.aliases {
            aliases.push((self.symbol(alias)?, self.symbol(target)?));
        }
        let aliases = self.nullable_map(aliases)?;
        let mut refers = Vec::new();
        for (local, global) in &namespace.refers {
            refers.push((
                self.symbol(local)?,
                self.symbol(&format!("{}/{}", global.namespace(), global.name()))?,
            ));
        }
        let refers = self.map_values(refers)?;
        let exclusions = namespace
            .excluded_core
            .iter()
            .map(|name| self.symbol(name))
            .collect::<Result<Vec<_>>>()?;
        let exclusions = self.recipe(Recipe::Set(exclusions))?;
        self.charge(namespace.identities.len().saturating_mul(2))?;
        let mut names = namespace
            .identities
            .iter()
            .map(|global| global.name())
            .collect::<Vec<_>>();
        let names = self.name_index(&mut names)?;
        self.map(vec![
            ("name", name),
            ("requires", aliases),
            ("suss/refers", refers),
            ("excludes", exclusions),
            ("suss/binding-index", names),
        ])
    }
    pub(super) fn namespace(&mut self, namespace: &Arc<SourceNamespace>, depth: usize) -> Result<Value> {
        Self::depth(depth)?;
        if self.native_namespace_membership {
            let key = Arc::as_ptr(namespace) as usize;
            self.charge(1)?;
            if let Some((_, value)) = self.namespaces.get(&key) { return Ok(*value); }
            let value = self.namespace_membership(namespace)?;
            self.namespaces.insert(key, (namespace.clone(), value));
            return Ok(value);
        }
        let fact_count = namespace.aliases.len()
            + namespace.refers.len()
            + namespace.used_refers.len()
            + namespace.renamed_refers.len()
            + namespace.excluded_core.len()
            + namespace.macro_aliases.len()
            + namespace.macro_refers.len()
            + namespace.used_macro_refers.len()
            + namespace.renamed_macro_refers.len()
            + namespace.identities.len()
            + namespace.declarations.len();
        let key = Arc::as_ptr(namespace) as usize;
        self.charge(1)?;
        if let Some((_, value)) = self.namespaces.get(&key) {
            return Ok(value.clone());
        }
        self.charge(fact_count.saturating_add(namespace.namespace.len()).saturating_add(1))?;
        let content_key = NamespaceKey::new(namespace);
        self.charge(fact_count.saturating_add(1))?;
        if let Some(value) = self.namespace_contents.get(&content_key) {
            let value = *value;
            // The content key owns a snapshot, keeping declaration Arc addresses
            // live for this graph's entire lifetime without cloning its maps.
            self.namespaces.insert(key, (namespace.clone(), value));
            return Ok(value);
        }
        let value = self.task(Task::Namespace(namespace.clone()))?;
        self.namespaces.insert(key, (namespace.clone(), value));
        self.namespace_contents.insert(content_key, value);
        Ok(value)
    }
    // The pinned namespace contract retains nil for unused ordinary requires,
    // ordinary uses and macro requires; rename and macro-use maps stay maps.
    pub(super) fn nullable_map(&mut self, entries: Vec<(Value, Value)>) -> Result<Value> {
        if entries.is_empty() {
            self.scalar(Literal::Nil)
        } else {
            self.map_values(entries)
        }
    }
    pub(super) fn namespace_record(
        &mut self,
        slot: Value,
        namespace: &Arc<SourceNamespace>,
        depth: usize,
    ) -> Result<Value> {
        let name = self.symbol(&namespace.namespace)?;
        let mut aliases = Vec::new();
        for (alias, target) in &namespace.aliases {
            aliases.push((self.symbol(alias)?, self.symbol(target)?));
        }
        let aliases = self.nullable_map(aliases)?;
        let mut refers = Vec::new();
        for (alias, target) in &namespace.refers {
            refers.push((
                self.symbol(alias)?,
                self.symbol(&format!("{}/{}", target.namespace(), target.name()))?,
            ));
        }
        let refers = self.map_values(refers)?;
        let mut uses = Vec::new();
        let mut renames = Vec::new();
        for (local, target) in &namespace.refers {
            if namespace.used_refers.contains(local) {
                uses.push((self.symbol(local)?, self.symbol(target.namespace())?));
            }
            if namespace.renamed_refers.contains(local) {
                renames.push((
                    self.symbol(local)?,
                    self.symbol(&format!("{}/{}", target.namespace(), target.name()))?,
                ));
            }
        }
        let uses = self.nullable_map(uses)?;
        let renames = self.map_values(renames)?;
        let mut macro_aliases = Vec::new();
        for (alias, target) in &namespace.macro_aliases {
            macro_aliases.push((self.symbol(alias)?, self.symbol(target)?));
        }
        let macro_aliases = self.nullable_map(macro_aliases)?;
        let mut macro_uses = Vec::new();
        let mut macro_renames = Vec::new();
        for (local, (ns, original)) in &namespace.macro_refers {
            if namespace.used_macro_refers.contains(local) {
                macro_uses.push((self.symbol(local)?, self.symbol(ns)?));
            }
            if namespace.renamed_macro_refers.contains(local) {
                macro_renames.push((
                    self.symbol(local)?,
                    self.symbol(&format!("{ns}/{original}"))?,
                ));
            }
        }
        let macro_uses = self.map_values(macro_uses)?;
        let macro_renames = self.map_values(macro_renames)?;
        let exclusions = namespace
            .excluded_core
            .iter()
            .map(|name| self.symbol(name))
            .collect::<Result<Vec<_>>>()?;
        self.charge(0)?;
        let exclusions = self.recipe(Recipe::Set(exclusions))?;
        let mut declarations = Vec::new();
        for global in &namespace.identities {
            let short = self.symbol(global.name())?;
            let record = self.declaration(global, namespace.declarations.get(global), depth + 1)?;
            declarations.push((short, record));
        }
        let declarations = self.map_values(declarations)?;
        // Literal creation sites, pinned analyzer.cljc c4295f3:
        // ns-info 3504-3517 / require-info 3588-3600 are merged into
        // compiler namespace state. :defs is created by ensure-defs 5091
        // (also parse :def assoc-in 2093), not inferred from lookup spelling.
        // This proof applies only to this namespace-record constructor.
        field_map_in_task_slot!(self, slot; [
                ("name", name),
                ("requires", aliases),
                ("suss/refers", refers),
                ("uses", uses),
                ("renames", renames),
                ("require-macros", macro_aliases),
                ("use-macros", macro_uses),
                ("rename-macros", macro_renames),
                ("excludes", exclusions),
                ("defs", declarations),
            ])
    }
}
