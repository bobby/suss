//! Bounded original bootstrap lowering, not copied upstream macro source.

mod extensions;
mod protocols;
mod schema;
mod types;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MethodContext {
    // Public type and reify forms require separate method declarations.
    Inline,
    // Generated extend-type inside an intrinsic type uses grouped arities
    // but owns its fields and keeps the receiver across recur.
    Intrinsic,
    Extension,
}

use super::*;
use crate::portable::resolve::{NominalForm, ProtocolMethod};

/// Core types whose final fields are public API. Clojure Var.Unbound.v is
/// the actual Var reference, not storage arrays, capabilities or hash caches.
/// Their descriptors remain closed to extension, and ordinary final-field
/// guards reject writes (#278).
const PUBLIC_FIELD_TYPES: &[&str] = &["VarUnbound", "ExceptionInfo"];
/// Core types whose constructors user code may call, while their fields stay
/// private (#279): those core macro expansions construct in user code
/// (defrecord's seq and iterator, lazy-seq, delay, defmulti), as Clojure's
/// MapEntry, LazySeq, Delay and MultiFn constructors are public, and the string writer and its
/// buffer, the counterparts of Clojure's public java.io.StringWriter.
const CONSTRUCTIBLE_TYPES: &[&str] = &[
    "MapEntry", "RecordIter", "LazySeq", "Delay", "MultiFn", "StringBufferWriter", "BootstrapPrinterStringBuffer",
];
/// User-facing collection classes whose whitelisted statics (EMPTY, fromArray
/// and similar) user code may read; their fields and other statics stay
/// private, like Clojure's package-private node classes.
const PUBLIC_STATIC_TYPES: &[&str] = &[
    "PersistentVector", "PersistentArrayMap", "PersistentHashMap", "PersistentHashSet",
    "PersistentTreeMap", "PersistentTreeSet", "PersistentQueue", "List",
];


/// Clojure's `Compiler.munge` of a type name (#304): the class name Clojure
/// gives a `deftype` or `defrecord`, which printing and record literals use.
pub(crate) fn munge_class_part(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        out.push_str(match c {
            '-' => "_",
            ':' => "_COLON_",
            '+' => "_PLUS_",
            '>' => "_GT_",
            '<' => "_LT_",
            '=' => "_EQ_",
            '~' => "_TILDE_",
            '!' => "_BANG_",
            '@' => "_CIRCA_",
            '#' => "_SHARP_",
            '\'' => "_SINGLEQUOTE_",
            '"' => "_DOUBLEQUOTE_",
            '%' => "_PERCENT_",
            '^' => "_CARET_",
            '&' => "_AMPERSAND_",
            '*' => "_STAR_",
            '|' => "_BAR_",
            '{' => "_LBRACE_",
            '}' => "_RBRACE_",
            '[' => "_LBRACK_",
            ']' => "_RBRACK_",
            '/' => "_SLASH_",
            '\\' => "_BSLASH_",
            '?' => "_QMARK_",
            c => {
                out.push(c);
                continue;
            }
        });
    }
    out
}
/// A type's class name, `namespace-munge` of its namespace and its munged
/// name: `my-ns/T` is `my_ns.T`, as in Clojure.
pub(crate) fn class_name(namespace: &str, name: &str) -> String {
    format!("{}.{}", class_package(namespace), munge_class_part(name))
}
pub(crate) fn class_package(namespace: &str) -> String { namespace.replace('-', "_") }

/// Clojure's types inherit `Object/toString`, `Name@hex` (#304). Unless an
/// `Object` section defines `toString`, add one that calls core's `helper`
/// (`object-string`, or `source-object-string` outside core), in the first
/// `Object` section, as records do.
fn default_to_string(impls: &[Form], helper: &str) -> Vec<Form> {
    let is_symbol = |form: &Form, name: &str| {
        matches!(&form.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && symbol.name == name)
    };
    let mut object = false;
    for form in impls {
        if let Kind::Symbol(_) = &form.kind {
            object = is_symbol(form, "Object");
        } else if let Kind::List(items) = &form.kind {
            if object && items.first().is_some_and(|head| is_symbol(head, "toString")) {
                return impls.to_vec();
            }
        }
    }
    let synthetic = |kind: Kind| Form { span: 0..0, metadata: Vec::new(), kind };
    let symbol = |name: &str, namespace: Option<&str>| {
        synthetic(Kind::Symbol(suss_reader::Symbol { namespace: namespace.map(str::to_owned), name: name.to_owned() }))
    };
    let this = "this__object_string";
    let method = synthetic(Kind::List(vec![
        symbol("toString", None),
        synthetic(Kind::Vector(vec![symbol(this, None)])),
        synthetic(Kind::List(vec![symbol(helper, Some("suss.core")), symbol(this, None)])),
    ]));
    let mut out = impls.to_vec();
    match out.iter().position(|form| is_symbol(form, "Object")) {
        Some(index) => out.insert(index + 1, method),
        None => out.extend([symbol("Object", None), method]),
    }
    out
}

impl Analyzer<'_> {
    pub(super) fn nominal(&self, form: &Form, operation: Nominal, arguments: Vec<Hir>) -> Hir {
        let operation = match operation {
            Nominal::NamedGet if self.privileged => Nominal::CoreNamedGet,
            Nominal::NamedSet if self.privileged => Nominal::CoreNamedSet,
            operation => operation,
        };
        // Unprivileged named access also passes the enclosing type's class
        // value, or nil, for the run-time field privacy guard (#278). Accesses
        // that already carry it (a lexical field read turned into a set!) keep it.
        let mut arguments = arguments;
        let callable = matches!((operation, arguments.len()), (Nominal::CallableGet, 3)) && !self.privileged;
        if callable || matches!((operation, arguments.len()), (Nominal::NamedGet, 2) | (Nominal::NamedSet, 3)) {
            let caller = match self.field_owner {
                Some(owner) => self.local(form, owner),
                None => self.literal_form(form, Literal::Nil),
            };
            if callable { arguments.push(caller) } else { arguments.insert(2, caller) }
        }
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: operation.result(),
            kind: std::sync::Arc::new(Expression::Nominal {
                operation,
                arguments,
            }),
        }
    }
    /// Core bootstrap types get descriptors whose internals are private,
    /// except the few value types whose fields are their public API.
    /// User descriptors also carry their mutable field names (#278).
    /// Inline methods with the default toString, when core defines it: a
    /// session without core keeps types without one. Core's own types have no
    /// prototype to reparent, so they call `object-string` directly.
    fn with_default_to_string(&self, impls: &[Form]) -> Vec<Form> {
        let helper = match self.environment.current_namespace(self.phase) {
            "suss.core" | "cljs.core" => "object-string",
            _ => "source-object-string",
        };
        if self.environment.declares(self.phase, "suss.core", helper) {
            default_to_string(impls, helper)
        } else {
            impls.to_vec()
        }
    }
    /// Every descriptor also carries the type's printed name, last (#304).
    fn type_descriptor(&self, form: &Form, name: Option<&str>, printed: String, mut schema: Vec<Hir>, mutable: Vec<Hir>) -> Hir {
        let listed = |list: &[&str]| name.is_some_and(|name| list.contains(&name));
        let operation = if !self.privileged {
            let count = mutable.len();
            schema.extend(mutable);
            Nominal::Descriptor(count)
        } else if listed(PUBLIC_FIELD_TYPES) {
            Nominal::CoreClosedDescriptor
        } else if listed(PUBLIC_STATIC_TYPES) {
            Nominal::CoreStaticsDescriptor
        } else if listed(CONSTRUCTIBLE_TYPES) {
            Nominal::CoreConstructibleDescriptor
        } else {
            Nominal::CoreDescriptor
        };
        schema.push(self.literal_form(form, Literal::String(printed.encode_utf16().collect())));
        self.nominal(form, operation, schema)
    }
    pub(super) fn local(&self, form: &Form, id: BindingId) -> Hir {
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Local(id)),
        }
    }
    pub(super) fn literal_form(&self, form: &Form, literal: Literal) -> Hir {
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: literal.ty(),
            kind: std::sync::Arc::new(Expression::Literal(literal)),
        }
    }
    pub(super) fn fresh_binding(&mut self, form: &Form, value: Hir) -> Binding {
        let id = BindingId(self.next);
        self.next += 1;
        Binding {
            id,
            name: format!("$nominal{}", id.0),
            span: form.span.clone(),
            metadata: Vec::new(),
            value,
        }
    }
    fn nominal_definition(
        &mut self,
        form: &Form,
        name: &Form,
        initializer: Hir,
    ) -> Result<Hir, Diagnostic> {
        let mut definition = self.definition(form, &[name.clone()], false)?;
        let Expression::Definition {
            initializer: target,
            ..
        } = definition.kind_mut()
        else {
            unreachable!()
        };
        *target = Some(Box::new(initializer));
        Ok(definition)
    }
    /// Republish a protocol's value or method wrapper in its hidden native
    /// global; each defprotocol replaces it, as it replaces the public var.
    fn protocol_native_definition(
        &mut self,
        form: &Form,
        protocol: &Global,
        method: Option<&str>,
        value: Hir,
    ) -> Hir {
        let global = self.environment.protocol_native(protocol, method, self.privileged);
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Definition { compiler_root: false, bindable: None, result: None, constant: None,
                global,
                name_metadata: Vec::new(),
                name_span: form.span.clone(),
                docstring: None,
                initializer: Some(Box::new(value)),
                once: false,
                linked: None,
            }),
        }
    }
    /// The native cell of the protocol's current definition: core's own for a
    /// protocol shipped core defined, otherwise the user definition's.
    fn protocol_native_value(&mut self, form: &Form, protocol: &Global, method: Option<&str>) -> Hir {
        let privileged = self.environment.core_protocols.contains(protocol);
        let global = self.environment.protocol_native(protocol, method, privileged);
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(global)),
        }
    }
    // Unlike satisfies?, the Suss implements? macro tests a syntactic
    // name even after the protocol Var has been redefined. The empty
    // method name is reserved for markers. Core has a single identity.
    fn direct_marker(&mut self, form: &Form, protocol: &Global) -> Hir {
        let slot = usize::from(protocol.namespace() != "suss.core");
        self.stable_key(form, protocol, "", slot, vec![])
    }

    pub(super) fn stable_key(
        &mut self,
        form: &Form,
        protocol: &Global,
        method: &str,
        arity: usize,
        schema: Vec<Hir>,
    ) -> Hir {
        self.protocol_key_binding(form, protocol, method, arity, schema, true)
    }

    /// References can precede a core protocol declaration. A user declaration
    /// instead installs a fresh key, leaving previously captured values intact.
    fn protocol_key_binding(
        &mut self,
        form: &Form,
        protocol: &Global,
        method: &str,
        arity: usize,
        schema: Vec<Hir>,
        once: bool,
    ) -> Hir {
        let global = self.environment.protocol_key(protocol, method, arity);
        // A key is never a type value. Its name is for `missing-method`.
        let mut schema = schema;
        let name = if method.is_empty() { String::new() } else {
            format!("{}/{} {method}", protocol.namespace(), protocol.name())
        };
        schema.push(self.literal_form(form, Literal::String(name.encode_utf16().collect())));
        let descriptor = self.nominal(form, Nominal::Descriptor(0), schema);
        let initialize = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Definition { compiler_root: false, bindable: None, result: None, constant: None,
                global: global.clone(),
                name_metadata: Vec::new(),
                name_span: form.span.clone(),
                docstring: None,
                initializer: Some(Box::new(descriptor)),
                once,
                linked: None,
            }),
        };
        let read = Hir {
            source: None,
            span: form.span.clone(),
            metadata: Vec::new(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Global(global)),
        };
        self.do_hir(form, vec![initialize, read])
    }
    /// Prepare one source callee before its arguments. Under ADR-0004 the
    /// call site itself tests for a closure, and every other callable goes out
    /// of line to the runtime's `call-k`, which binds IFn's `-invoke` after the
    /// arguments are evaluated, as Clojure's `invoke` dispatches.
    pub(super) fn prepare_source_callee(
        &mut self,
        _form: &Form,
        value: Hir,
        _arity: usize,
    ) -> Result<Hir, Diagnostic> {
        Ok(value)
    }
    pub(super) fn callable_named_get(&mut self, form: &Form, owner: Hir, name: Hir, spelling: &str) -> Result<Hir, Diagnostic> {
        if !matches!(spelling, "call" | "apply") && !spelling.starts_with("cljs$core$IFn$_invoke$arity$") {
            return Ok(self.nominal(form, Nominal::NamedGet, vec![owner, name]));
        }
        let protocol = self.environment.protocols.keys().find(|global| global.phase() == self.phase && global.namespace() == "suss.core" && global.name() == "IFn").cloned();
        let Some(protocol) = protocol else { return Ok(self.nominal(form, Nominal::NamedGet, vec![owner, name])); };
        let table = self.environment.protocol_key(&protocol, "$callable-property-keys", 22);
        if !self.fragment_initializers.contains_key(&table) {
            let keys = (1..=22).map(|arity| {
                let schema = (0..arity).map(|_| self.literal_form(form, Literal::String(vec![]))).collect();
                self.stable_key(form, &protocol, "-invoke", arity, schema)
            }).collect();
            let keys = self.nominal(form, Nominal::Array, keys);
            let definition = Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Definition { compiler_root: false, bindable: None, result: None, constant: None, global: table.clone(), name_metadata: vec![], name_span: form.span.clone(), docstring: None,
                    initializer: Some(Box::new(keys)), once: true , linked: None }) };
            self.fragment_initializers.insert(table.clone(), definition);
        }
        let keys = Hir { source: None, span: form.span.clone(), metadata: vec![], ty: Type::Value, kind: std::sync::Arc::new(Expression::Global(table)) };
        Ok(self.nominal(form, Nominal::CallableGet, vec![owner, name, keys]))
    }
    fn named_global(&self, name: &Form) -> Result<Global, Diagnostic> {
        let Kind::Symbol(symbol) = &name.kind else {
            return Err(fail(
                name.span.clone(),
                "Expected a resolved type/protocol name",
            ));
        };
        Ok(self
            .environment
            .resolve(self.phase, symbol, name.span.clone())?
            .global()
            .clone())
    }
    pub(super) fn do_hir(&self, form: &Form, items: Vec<Hir>) -> Hir {
        Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: items.last().map_or(Type::Nil, |item| item.ty),
            kind: std::sync::Arc::new(Expression::Do(items)),
        }
    }
    pub(super) fn nominal_form(
        &mut self,
        form: &Form,
        args: &[Form],
        operation: NominalForm,
    ) -> Result<Hir, Diagnostic> {
        match operation {
            NominalForm::Instance => {
                if args.len() != 2 {
                    return Err(fail(
                        form.span.clone(),
                        "instance? requires exactly two operands",
                    ));
                }
                if self.names_object(&args[0]) {
                    return Err(fail(args[0].span.clone(), "No value is an instance of Object in Suss. Use some? to test for a value other than nil"));
                }
                let arguments = args
                    .iter()
                    .map(|argument| self.form(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.nominal(form, Nominal::Instance, arguments))
            }
            NominalForm::Implements => {
                if args.len() != 2 {
                    return Err(fail(
                        form.span.clone(),
                        "implements? requires a protocol name and value",
                    ));
                }
                // The pin resolves the protocol syntactically and tests direct
                // implementation only. Native/default fallback is satisfies?.
                let protocol = self.named_global(&args[0])?;
                let marker = self.direct_marker(&args[0], &protocol);
                let value = self.form(&args[1])?;
                Ok(self.nominal(form, Nominal::Satisfies, vec![marker, value]))
            }
            NominalForm::Satisfies => {
                if args.len() != 2 {
                    return Err(fail(
                        form.span.clone(),
                        "satisfies? requires a protocol name and value",
                    ));
                }
                // Evaluate the protocol expression before the receiver and
                // keep the same value for the marker test and native fallback.
                let protocol = self.form(&args[0])?;
                let protocol_binding = self.fresh_binding(&args[0], protocol);
                let protocol_value = self.local(&args[0], protocol_binding.id);
                let value = self.form(&args[1])?;
                let binding = self.fresh_binding(&args[1], value);
                let value = self.local(&args[1], binding.id);
                let condition = if self.privileged {
                    // The bootstrap's stable names permit monomorphic marker sites.
                    let global = self.named_global(&args[0])?;
                    let marker = self.stable_key(&args[0], &global, "", 0, vec![]);
                    self.nominal(form, Nominal::Satisfies, vec![marker, value.clone()])
                } else {
                    // A dynamic protocol can vary for the same receiver. The
                    // descriptor-only inline cache is invalid for these sites.
                    self.nominal(form, Nominal::ProtocolSatisfies, vec![protocol_value.clone(), value.clone()])
                };
                let symbol = suss_reader::Symbol {
                    namespace: Some("suss.core".into()),
                    name: "native-satisfies?".into(),
                };
                let (callee, ty) = self.global_value(&symbol, form.span.clone())?;
                let alternative = Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: Vec::new(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Call {
                        callee: Box::new(Hir {
                            source: None,
                            span: form.span.clone(),
                            metadata: Vec::new(),
                            ty,
                            kind: std::sync::Arc::new(callee),
                        }),
                        arguments: vec![protocol_value, value],
                    }),
                };
                let body = Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::If {
                        condition: Box::new(condition),
                        consequent: Box::new(self.literal_form(form, Literal::Bool(true))),
                        alternative: Box::new(alternative),
                    }),
                };
                Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: Type::Value,
                    kind: std::sync::Arc::new(Expression::Let {
                        bindings: vec![protocol_binding, binding],
                        body: Box::new(body),
                    }),
                })
            }
            NominalForm::Deftype => self.type_definition(form, args),
            NominalForm::DeftypeInternal => self.source_type_definition(form, args, false),
            NominalForm::DefrecordInternal => self.source_type_definition(form, args, true),
            NominalForm::Defprotocol => self.protocol_definition(form, args),
            NominalForm::Reify => self.reify_definition(form, args),
            NominalForm::ResolvedForm => self.resolved_form(form, args),
            NominalForm::ExtendType => {
                let Some(class) = args.first() else {
                    return Err(fail(form.span.clone(), "extend-type requires a type"));
                };
                if self.names_object(class) {
                    return Err(fail(class.span.clone(), "A protocol can't be extended to Object in Suss. Use default, which applies to nil too and to every value whose type has no implementation"));
                }
                self.check_builtin_extension(class, &args[1..])?;
                if let Some(kind) = NativeKind::from_form(class) {
                    let mut effects = self.native_protocol_extensions(form, &args[1..], kind)?;
                    effects.push(self.literal_form(form, Literal::Nil));
                    return Ok(self.do_hir(form, effects));
                }
                if matches!(&class.kind, Kind::Symbol(symbol) if symbol.namespace.is_none() && matches!(symbol.name.as_str(), "symbol" | "bigint"))
                {
                    return Err(fail(
                        class.span.clone(),
                        "Native symbol/bigint values are not lowered yet",
                    ));
                }
                let inline_fields = match &class.kind {
                    Kind::Symbol(symbol) if symbol.namespace.is_some() || !self.locals.contains_key(&symbol.name) => {
                        let target = self.named_global(class)?;
                        self.type_body_fields.iter().rev()
                            .find(|(global, _, _, _)| *global == target)
                            .map(|(_, declaration, fields, class)| (declaration.clone(), fields.clone(), *class))
                    }
                    _ => None,
                };
                // Inline methods extend the class being defined, not whatever
                // its global names when the body runs: they own its fields.
                let mut value = match &inline_fields {
                    Some((_, _, own)) => self.local(class, *own),
                    None => self.form(class)?,
                };
                if !self.privileged && self.extends_core_protocol(&args[1..]) {
                    // The class may be an alias, local or expression; check its
                    // run-time identity, not only its spelling.
                    value = self.nominal(class, Nominal::BuiltinClassGuard, vec![value]);
                }
                let binding = self.fresh_binding(class, value);
                let class_value = self.local(class, binding.id);
                let context = if inline_fields.is_some() {
                    MethodContext::Intrinsic
                } else {
                    MethodContext::Extension
                };
                let (type_declaration, fields) = inline_fields
                    .map(|(declaration, fields, _)| (declaration, fields))
                    .unwrap_or_else(|| (class.clone(), Vec::new()));
                let mut effects = self.protocol_extensions(form, &args[1..], class_value,
                    &fields, context, &type_declaration)?;
                effects.push(self.literal_form(form, Literal::Nil));
                let body = self.do_hir(form, effects);
                Ok(Hir {
                    source: None,
                    span: form.span.clone(),
                    metadata: form.metadata.clone(),
                    ty: body.ty,
                    kind: std::sync::Arc::new(Expression::Let {
                        bindings: vec![binding],
                        body: Box::new(body),
                    }),
                })
            }
        }
    }
}

#[cfg(all(test, not(suss_generator)))]
mod object_callback_tests {
    use super::*;
    use suss_reader::forms::{read_forms, resolve_conditionals};

    #[test]
    fn object_variadic_callback_retains_rest_class_and_receiver_arity() {
        for phase in [Phase::Runtime, Phase::Macro] {
            let mut environment = Environment::default();
            environment.enter_namespace(phase, "cljs.core").unwrap();
            let source = "(declare IndexedSeq) (deftype Buffer [some-field] Object (append [this & values] values))";
            let forms = resolve_conditionals(read_forms(source).unwrap()).unwrap();
            let (hir, _) = prepare(&forms, 0..source.len(), &environment, phase).unwrap();
            fn callback(hir: &Hir) -> Option<&Hir> {
                match &*hir.kind {
                    Expression::Nominal {
                        operation: Nominal::ObjectSet,
                        arguments,
                    } => Some(&arguments[2]),
                    Expression::Do(items) => items.iter().find_map(callback),
                    Expression::Let { bindings, body } => bindings
                        .iter()
                        .find_map(|binding| callback(&binding.value))
                        .or_else(|| callback(body)),
                    _ => None,
                }
            }
            let Expression::GeneralFunction {
                methods,
                rest_class,
                ..
            } = &*callback(&hir).expect("actual ObjectSet callback").kind
            else {
                panic!("variadic callback must use general dispatch")
            };
            assert_eq!(methods.len(), 1);
            assert!(methods[0].variadic);
            assert_eq!(
                methods[0].parameters.len(),
                2,
                "receiver plus raw rest parameter"
            );
            assert!(
                rest_class.is_some(),
                "real rest sequence class must be resolved"
            );
        }
    }

    #[test]
    fn host_property_munge_preserves_empty_reserved_policy() {
        let source = read_forms("some-field").unwrap().remove(0);
        assert_eq!(
            Analyzer::property_name(&source, ".-some-field").unwrap(),
            "some_field"
        );
        assert_eq!(Analyzer::property_name(&source, ".-null").unwrap(), "null");
        assert_eq!(
            crate::portable::compiler_names::munge_name(&"null".encode_utf16().collect::<Vec<_>>()),
            "null$".encode_utf16().collect::<Vec<_>>()
        );
        assert!(
            Analyzer::property_name(&source, ".-nested.path").is_err(),
            "nested access cannot be flattened into a single property"
        );
    }
}
