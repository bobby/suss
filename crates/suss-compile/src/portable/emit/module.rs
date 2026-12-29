use super::*;

/// The caller must verify this exact immutable graph before entry.
pub(crate) fn emit_verified(ir: &IrFunction, trace: Option<&crate::portable::SourceOrigin>) -> Result<Vec<u8>, Diagnostic> {
    emit_module(ir, None, trace)
}

pub(crate) fn emit_module(ir: &IrFunction, core: Option<&mut crate::portable::core_bindings::Plan>,
    trace: Option<&crate::portable::SourceOrigin>) -> Result<Vec<u8>, Diagnostic> {
    let fail = |message: &str| Diagnostic {
        span: ir.span.clone(),
        message: message.into(),
    };
    let mut bodies = Vec::new();
    let mut dispatchers = Vec::new();
    let mut futures = Vec::new();
    collect_bodies(ir, &mut bodies, &mut dispatchers, &mut futures);
    let singles = bodies.iter().copied().filter(|body| !dispatchers.iter()
        .any(|general| general.methods.iter().any(|method| std::ptr::eq(method, *body))))
        .collect::<Vec<_>>();
    let imports::Imports { mut names, mut globals, rest_site_used, throws, callee_guard } =
        imports::collect(ir, &bodies, &futures);
    // Direct links (#360): links this fragment defines, and links it calls
    // that an earlier fragment defined, whose closure global and entries it
    // imports from that fragment's `suss.link.n`.
    let mut defined_links = std::collections::BTreeMap::new();
    let mut read_links = BTreeSet::new();
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for block in &function.blocks {
            for inst in &block.instructions {
                match &inst.operation {
                    Operation::Nominal { operation: Nominal::DirectLinkDefine(link), arguments } => {
                        defined_links.insert(*link, closure_definition(function, arguments[0])
                            .ok_or_else(|| fail("Direct link of a value that isn't a closure"))?);
                    }
                    Operation::Nominal { operation: Nominal::DirectLinkRead(link), .. } => {
                        read_links.insert(*link);
                    }
                    _ => {}
                }
            }
        }
    }
    // Packed (slot, definition) operands, by part.
    let defined_definitions = defined_links.iter()
        .map(|(link, source)| (crate::portable::hir::link_parts(*link).1, (crate::portable::hir::link_parts(*link).0, source)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let owned_slots = defined_definitions.iter().filter(|(definition, (slot, _))| *definition == slot)
        .map(|(_, (slot, _))| *slot).collect::<BTreeSet<_>>();
    let mut slots = BTreeSet::new();
    let mut called = BTreeSet::new();
    for link in defined_links.keys().chain(&read_links) {
        let (slot, definition) = crate::portable::hir::link_parts(*link);
        slots.insert(slot);
        if read_links.contains(link) {
            called.insert(definition);
        }
    }
    // Core field reads by a plain literal name get an inline cache (#361):
    // a site's last descriptor and its field's index, in two globals. So do
    // core field writes (#446).
    let mut field_site_list = vec![];
    let mut write_site = false;
    let mut user_site = false;
    // Of those, the `.-length` reads, which test for a string first.
    let mut length_sites = std::collections::HashSet::new();
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        let literals = function.blocks.iter().flat_map(|block| &block.instructions)
            .filter_map(|inst| match &inst.operation {
                Operation::Literal(Literal::String(units)) => Some((inst.result, units)),
                _ => None,
            })
            .collect::<std::collections::HashMap<_, _>>();
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: operation @ (Nominal::CoreNamedGet | Nominal::CoreNamedSet | Nominal::NamedGet), arguments } = &inst.operation
                && literals.get(&arguments[1]).is_some_and(|units| plain_field_name(units))
            {
                let site = (function as *const IrFunction as usize, inst.result.0 as u32);
                // User reads, with their caller operand, too (#462).
                if *operation == Nominal::NamedGet {
                    if arguments.len() == 3 {
                        user_site = true;
                        field_site_list.push(site);
                    }
                    continue;
                }
                if *operation == Nominal::CoreNamedSet {
                    write_site = true;
                    field_site_list.push(site);
                    continue;
                }
                if literals[&arguments[1]].iter().copied().eq("length".encode_utf16()) {
                    length_sites.insert(site);
                }
                field_site_list.push(site);
            }
        }
    }
    if !field_site_list.is_empty() {
        names.insert("named-site-get");
    }
    if write_site {
        names.insert("named-site-set");
    }
    if user_site {
        names.insert("user-named-site-get");
    }
    // Protocol method lookups cache a few descriptors (#355), each with its
    // method and the protocol epoch it was found at.
    let mut method_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            // Marker tests (`implements?`) cache their answer the same way.
            if let Operation::Nominal { operation: Nominal::MethodGet | Nominal::Satisfies, .. } = &inst.operation {
                method_site_list.push((function as *const IrFunction as usize, inst.result.0 as u32));
            }
        }
    }
    // Cache the constructor and descriptor of an admitted type.
    let mut construct_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::Construct | Nominal::ScalarVectorGuard | Nominal::ScalarMapEntryGuard, .. } = &inst.operation {
                construct_site_list.push((function as *const IrFunction as usize, inst.result.0 as u32));
            }
        }
    }
    // `instance?` tests keep their last source class, its descriptor and the
    // last object descriptor refused for it (#801).
    let mut instance_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::Instance, .. } = &inst.operation {
                instance_site_list.push((function as *const IrFunction as usize, inst.result.0 as u32));
            }
        }
    }
    // Native protocol sites cache their protocol fn, the receiver's kind, the
    // protocol epoch and the implementation found (#445).
    let mut native_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::NativeMethodGet, .. } = &inst.operation {
                native_site_list.push((function as *const IrFunction as usize, inst.result.0 as u32));
            }
        }
    }
    // Closure call sites cache their last callee and its entry (#378): a
    // closure's code never changes, and an entry held in a global calls
    // without wasmtime's out-of-line function-reference read from a struct.
    // Callees the function makes or direct-links call their entries
    // statically.
    //
    // A protocol method's call site keeps as many (#801) as its method lookup
    // keeps receiver types: the callees of a site that serves several types
    // alternate, and every miss costs two out-of-line reads.
    //
    // A callee check reads the cache of the call it guards (#801). Each call
    // lowers to its check, its arguments, then the call, so the open check on
    // the same callee nearest before a call is that call's. A check may be
    // paired with any site: whatever a site holds has passed a check.
    let mut call_site_list = vec![];
    let mut callee_pair_list = vec![];
    let mut primitive_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        let static_callees = function.blocks.iter().flat_map(|block| &block.instructions)
            .filter(|inst| matches!(&inst.operation,
                Operation::MakeClosure { .. } | Operation::MakeGeneralClosure { .. }
                | Operation::Nominal { operation: Nominal::DirectLinkRead(_), .. }))
            .map(|inst| inst.result)
            .collect::<std::collections::HashSet<_>>();
        let methods = cached_checks::method_callees(function);
        let mut open_checks = std::collections::HashMap::<_, Vec<u32>>::new();
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::CheckCallee, arguments } = &inst.operation {
                open_checks.entry(arguments[0]).or_default().push(inst.result.0 as u32);
            }
            if let Operation::Call { operands, primitive } = &inst.operation
                && operands.len() - 1 <= runtime_abi::MAX_FIXED as usize
                && !static_callees.contains(&operands[0])
            {
                if let Some(check) = open_checks.get_mut(&operands[0]).and_then(Vec::pop) {
                    callee_pair_list.push(((function as *const IrFunction as usize, check), (function as *const IrFunction as usize, inst.result.0 as u32)));
                }
                call_site_list.push(((function as *const IrFunction as usize, inst.result.0 as u32), operands.len() as u32 - 1,
                    if methods.contains(&operands[0]) { PROTOCOL_SITE_WAYS } else { 1 }));
                if let Some(shape) = primitive && shape.fixed(operands.len() - 1).is_some() {
                    primitive_site_list.push(((function as *const IrFunction as usize, inst.result.0 as u32), shape, operands.len() - 1));
                }
            }
        }
    }
    // Method call sites, `(.m obj …)`, cache their last method, its function
    // and its entry (#462), as closure call sites do: three globals each.
    let mut object_call_site_list = vec![];
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::ObjectInvoke, arguments } = &inst.operation
                && arguments.len() >= 2
                && arguments.len() - 2 < runtime_abi::MAX_FIXED as usize
            {
                let n = arguments.len() - 2;
                names.insert(object_method_site_name(n));
                names.insert(object_method_call_name(n));
                object_call_site_list.push(((function as *const IrFunction as usize, inst.result.0 as u32), n as u32));
            }
        }
    }
    // Keyword literal caches (#387): one global per keyword cell read.
    let mut keyword_cache_list = std::collections::BTreeSet::new();
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Nominal { operation: Nominal::KeywordCacheGet(cache) | Nominal::KeywordCacheSet(cache) | Nominal::KeywordCacheEmpty(cache), .. } = &inst.operation {
                keyword_cache_list.insert(*cache);
            }
        }
    }
    for (_, k, _) in &call_site_list {
        names.insert(runtime_abi::CALL_ENTRY_EXPORTS[*k as usize]);
        names.insert(runtime_abi::CALL_FALLBACK_EXPORTS[*k as usize]);
    }

    let imported_slots = slots.iter().copied().filter(|slot| !owned_slots.contains(slot)).collect::<Vec<_>>();
    let imported_definitions = called.iter().copied().filter(|definition| !defined_definitions.contains_key(definition)).collect::<Vec<_>>();
    for definition in &imported_definitions {
        for k in 0..=runtime_abi::MAX_FIXED {
            names.insert(Box::leak(format!("link.{definition}.{k}").into_boxed_str()));
        }
    }
    let mut typed_links = std::collections::BTreeMap::new();
    let mut call_shapes = Vec::new();
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        let linked = function.blocks.iter().flat_map(|block| &block.instructions).filter_map(|instruction|
            match instruction.operation {
                Operation::Nominal { operation: Nominal::DirectLinkRead(link), .. } => Some((instruction.result, link)),
                _ => None,
            }).collect::<std::collections::HashMap<_, _>>();
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Operation::Call { operands, primitive: Some(shape) } = &instruction.operation {
                call_shapes.push(shape);
                if let Some(link) = linked.get(&operands[0])
                    && imported_definitions.contains(&crate::portable::hir::link_parts(*link).1)
                    && let Some(signature) = shape.fixed(operands.len() - 1)
                {
                    let name: &'static str = Box::leak(format!("link.{}.{}.typed", crate::portable::hir::link_parts(*link).1, operands.len() - 1).into_boxed_str());
                    typed_links.insert(name, signature);
                    names.insert(name);
                }
            }
        }
    }
    if let Some(plan) = core.as_ref() {
        names.extend(plan.imports());
        globals.extend(plan.cells.iter().cloned());
    }
    let names = names.into_iter().collect::<Vec<_>>();
    let globals = globals.into_iter().collect::<Vec<_>>();
    let mut types = runtime_abi::prelude();
    let mut imports = ImportSection::new();
    let mut next_import_type = runtime_abi::TYPE_COUNT;
    for name in &names {
        // An arity error or a call fallback is an entry, of the shared
        // group's `$callk` type.
        let entry = runtime_abi::ARITY_ERROR_EXPORTS.iter().position(|error| error == name)
            .or_else(|| runtime_abi::CALL_FALLBACK_EXPORTS.iter().position(|fallback| fallback == name));
        let scheduler = r#async::scheduler_import(name);
        // Reuse the ABI type directly. Dummy type slots for every arity
        // would be repeated in every top-level fragment.
        let ty = if let Some(k) = entry {
            runtime_abi::CALL + k as u32
        } else if let Some((_, k)) = link_entry(name) {
            runtime_abi::CALL + k
        } else {
            if let Some((params, result)) = scheduler {
                types.ty().function(params.iter().copied(), [result]);
            } else if let Some(signature) = typed_links.get(name) {
                let mut parameters = vec![VALUE];
                parameters.extend(signature.parameters.iter().copied().map(primitive::value_type));
                types.ty().function(parameters, [primitive::value_type(signature.result)]);
            } else {
                let (params, results) = runtime_abi::signature(name);
                types.ty().function(params.iter().copied(), results.iter().copied());
            }
            let index = next_import_type;
            next_import_type += 1;
            index
        };
        if let Some((link, _)) = link_entry(name.strip_suffix(".typed").unwrap_or(name)) {
            imports.import(&format!("suss.link.{link}"), name, EntityType::Function(ty));
        } else {
            let module = if scheduler.is_some() { "suss.bindings.runtime" } else { "suss.runtime" };
            imports.import(module, name, EntityType::Function(ty));
        }
    }
    // User fragments import their cells. Core owns them, immediately after
    // the runtime globals, and initializes them in its start function.
    let sentinels = if core.is_some() { 0 } else { globals.len() as u32 };
    for global in globals.iter().take(sentinels as usize) {
        imports.import(
            global.import_module(),
            &global.import_name(),
            EntityType::Global(GlobalType {
                val_type: runtime_abi::binding_cell_type(),
                mutable: false,
                shared: false,
            }),
        );
    }
    // False, true and undefined follow the binding cells (`sentinels`).
    for (name, _) in runtime_abi::SENTINEL_EXPORTS {
        imports.import(
            "suss.runtime",
            name,
            EntityType::Global(GlobalType {
                val_type: runtime_abi::sentinel_type(),
                mutable: false,
                shared: false,
            }),
        );
    }
    // Imported var slots, then imported definitions' code structs, follow
    // the sentinels.
    for slot in &imported_slots {
        imports.import(
            &format!("suss.slot.{slot}"),
            &format!("slot.{slot}"),
            EntityType::Global(GlobalType { val_type: VALUE, mutable: true, shared: false }),
        );
    }
    for definition in &imported_definitions {
        imports.import(
            &format!("suss.link.{definition}"),
            &format!("link.{definition}.code"),
            EntityType::Global(GlobalType { val_type: runtime_abi::code_type(), mutable: false, shared: false }),
        );
    }
    // The protocol epoch follows the imported link globals. Field sites also
    // cache methods under it (#378).
    let epoch_used = !method_site_list.is_empty() || !field_site_list.is_empty() || !native_site_list.is_empty();
    if epoch_used {
        imports.import(
            "suss.runtime",
            "protocol-epoch",
            EntityType::Global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }),
        );
    }
    let imported_link_globals = (imported_slots.len() + imported_definitions.len()) as u32;
    let epoch_global = sentinels + 3 + imported_link_globals;
    let imported_link_globals = imported_link_globals + u32::from(epoch_used);
    let not_callable_global = callee_guard.then_some(sentinels + 3 + imported_link_globals);
    if callee_guard {
        imports.import("suss.runtime", runtime_abi::NOT_CALLABLE_DESCRIPTOR_EXPORT,
            EntityType::Global(GlobalType {
                val_type: ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::DESCRIPTOR) }),
                mutable: false, shared: false,
            }));
    }
    let imported_link_globals = imported_link_globals + u32::from(callee_guard);
    let cell_base = if core.is_some() { 3 + imported_link_globals } else { 0 };
    let eval_type = next_import_type;
    types.ty().function([], [VALUE]);
    if throws {
        types.ty().function([VALUE], []);
        imports.import(
            "suss.runtime",
            "language-exception",
            EntityType::Tag(TagType {
                kind: TagKind::Exception,
                func_type_idx: eval_type + 1,
            }),
        );
    }
    let mut layout = Layout::new(
        &bodies, &singles, &dispatchers, futures.len(), &names,
        eval_type + 1 + u32::from(throws), globals.len() as u32 + 3 + imported_link_globals,
    ).map_err(|message| fail(message))?;
    captures::plan(ir, &mut layout);
    for definition in &layout.definitions {
        let mut fields = runtime_abi::closure_fields();
        fields.extend(definition.capture_reprs.iter().enumerate().map(|(index, repr)| FieldType {
            element_type: StorageType::Val(repr.val_type().unwrap_or(VALUE)),
            mutable: definition.clears.contains(&index),
        }));
        types.ty().subtype(&SubType {
            is_final: true,
            supertype_idx: Some(runtime_abi::CLOSURE),
            composite_type: CompositeType {
                inner: CompositeInnerType::Struct(StructType { fields: fields.into_boxed_slice() }),
                shared: false,
                descriptor: None,
                describes: None,
            },
        });
    }
    let mut next_type = eval_type + 1 + u32::from(throws) + layout.definitions.len() as u32;
    for body in bodies.iter().filter(|body| body.arity > runtime_abi::MAX_FIXED as usize) {
        let mut params = vec![closure_type(false)];
        params.extend(std::iter::repeat_n(VALUE, body.arity));
        types.ty().function(params, [VALUE]);
        next_type += 1;
    }
    // A linked definition's closure: a capture struct with no captures,
    // the same canonical type in every fragment.
    let link_type = next_type;
    if !read_links.is_empty() {
        types.ty().subtype(&SubType {
            is_final: true,
            supertype_idx: Some(runtime_abi::CLOSURE),
            composite_type: CompositeType {
                inner: CompositeInnerType::Struct(StructType { fields: runtime_abi::closure_fields().into_boxed_slice() }),
                shared: false,
                descriptor: None,
                describes: None,
            },
        });
    }
    let primitive = primitive::Types::new(&mut types, next_type + u32::from(!read_links.is_empty()), &bodies, &layout, &call_shapes);
    // Each slot's global, and each called definition's code struct global and
    // entries: imported, or this fragment's.
    let first_imported_link = globals.len() as u32 + 3;
    let first_owned_slot = first_imported_link + imported_link_globals + layout.definitions.len() as u32;
    let mut links = Links { link_type, slots: Default::default(), codes: Default::default(), entries: Default::default() };
    for (index, slot) in imported_slots.iter().enumerate() {
        links.slots.insert(*slot, first_imported_link + index as u32);
    }
    for (index, slot) in owned_slots.iter().enumerate() {
        links.slots.insert(*slot, first_owned_slot + index as u32);
    }
    let first_field_site = first_owned_slot + owned_slots.len() as u32;
    let field_sites = field_site_list.iter().enumerate()
        .map(|(index, site)| (*site, first_field_site + FIELD_SITE_GLOBALS * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_method_site = first_field_site + FIELD_SITE_GLOBALS * field_site_list.len() as u32;
    let method_sites = method_site_list.iter().enumerate()
        .map(|(index, site)| (*site, first_method_site + METHOD_SITE_GLOBALS * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_call_site = first_method_site + METHOD_SITE_GLOBALS * method_site_list.len() as u32;
    let mut next_call_site = first_call_site;
    let mut wide_call_sites = std::collections::HashSet::new();
    let call_sites = call_site_list.iter()
        .map(|(site, _, ways)| {
            let first = next_call_site;
            next_call_site += 2 * ways;
            if *ways > 1 { wide_call_sites.insert(first); }
            (*site, first)
        })
        .collect::<std::collections::HashMap<_, _>>();
    let callee_sites = callee_pair_list.iter().map(|(check, call)| (*check, call_sites[call]))
        .collect::<std::collections::HashMap<_, _>>();
    let first_keyword_cache = next_call_site;
    let keyword_caches = keyword_cache_list.iter().enumerate()
        .map(|(index, cache)| (*cache, first_keyword_cache + index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    // String literals and closure display names (#442): one global per
    // distinct value, after the keyword caches.
    let mut literal_list = std::collections::BTreeSet::new();
    // Exact numbers are immutable objects. One cache per emitted literal site
    // retains its identity across function calls; equal text at other sites
    // remains distinct. Indices follow traversal order, never process addresses.
    let mut exact_literal_sites = std::collections::HashMap::new();
    for function in std::iter::once(ir).chain(bodies.iter().map(|body| &body.function))
        .chain(futures.iter().map(|body| &body.continuation.function))
    {
        for inst in function.blocks.iter().flat_map(|block| &block.instructions) {
            match &inst.operation {
                Operation::Literal(Literal::String(units)) => {
                    literal_list.insert(units.clone());
                }
                Operation::Literal(Literal::ObjectNumber(_) | Literal::BigInt { .. } | Literal::Ratio { .. } | Literal::Decimal { .. }) => {
                    if let Some(site) = &inst.literal_site {
                        let next = exact_literal_sites.len();
                        exact_literal_sites.entry(std::sync::Arc::as_ptr(site) as usize).or_insert(next);
                    }
                }
                Operation::Nominal { operation: Nominal::CheckCallee, .. } => {
                    literal_list.insert(NOT_CALLABLE.encode_utf16().collect());
                }
                Operation::MakeClosure { body, .. } => literal_list.extend(body.display_name.clone()),
                Operation::MakeGeneralClosure { body, .. } => literal_list.extend(body.display_name.clone()),
                _ => {}
            }
        }
    }
    let first_literal = first_keyword_cache + keyword_cache_list.len() as u32;
    let literals = literal_list.iter().enumerate()
        .map(|(index, units)| (units.clone(), first_literal + index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_exact_literal = first_literal + literal_list.len() as u32;
    let exact_literals = exact_literal_sites.iter()
        .map(|(site, index)| (*site, first_exact_literal + *index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_construct_site = first_exact_literal + exact_literal_sites.len() as u32;
    let construct_sites = construct_site_list.iter().enumerate()
        .map(|(index, site)| (*site, first_construct_site + 2 * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_instance_site = first_construct_site + 2 * construct_site_list.len() as u32;
    let instance_sites = instance_site_list.iter().enumerate()
        .map(|(index, site)| (*site, first_instance_site + 3 * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_native_site = first_instance_site + 3 * instance_site_list.len() as u32;
    let first_object_call_site = first_native_site + 4 * native_site_list.len() as u32;
    let object_call_sites = object_call_site_list.iter().enumerate()
        .map(|(index, (site, _))| (*site, first_object_call_site + 3 * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    // The module's variadic rest seqs share one construction site (#466).
    let rest_site = rest_site_used.then_some(first_object_call_site + 3 * object_call_site_list.len() as u32 + primitive_site_list.len() as u32);
    let native_sites = native_site_list.iter().enumerate()
        .map(|(index, site)| (*site, first_native_site + 4 * index as u32))
        .collect::<std::collections::HashMap<_, _>>();
    let first_primitive_site = first_object_call_site + 3 * object_call_site_list.len() as u32;
    let primitive_sites = primitive_site_list.iter().enumerate().map(|(index, (site, _, _))|
        (*site, first_primitive_site + index as u32)).collect::<std::collections::HashMap<_, _>>();
    for (index, definition) in imported_definitions.iter().enumerate() {
        links.codes.insert(*definition, first_imported_link + imported_slots.len() as u32 + index as u32);
        let entries = (0..=runtime_abi::MAX_FIXED).map(|k| {
            names.iter().position(|name| *name == format!("link.{definition}.{k}")).expect("link import") as u32
        }).collect::<Vec<_>>();
        links.entries.insert(*definition, entries);
    }
    let mut defined_code = vec![];
    for (definition, (_, source)) in &defined_definitions {
        let index = match source {
            ClosureSource::Single(body) => layout.single_index(body),
            ClosureSource::General(body) => layout.general_index(body),
        };
        links.codes.insert(*definition, layout.definitions[index].global);
        links.entries.insert(*definition, layout.definitions[index].entries.to_vec());
        defined_code.push((*definition, layout.definitions[index].global, index));
    }
    let mut functions = FunctionSection::new();
    functions.function(eval_type);
    let mut exports = ExportSection::new();
    if core.is_none() {
        exports.export("eval", ExportKind::Func, names.len() as u32);
    }
    let mut code = CodeSection::new();
    let mut data = LiteralData::default();
    let context = Context { cell_base, sentinels, names: &names, globals: &globals, bodies: &bodies,
        dispatchers: &dispatchers, futures: &futures, layout: &layout, links: &links, field_sites: &field_sites, length_sites: &length_sites,
        method_sites: &method_sites, call_sites: &call_sites, wide_call_sites: &wide_call_sites, keyword_caches: &keyword_caches,
        literals: &literals, exact_literals: &exact_literals, construct_sites: &construct_sites, native_sites: &native_sites, object_call_sites: &object_call_sites, rest_site, primitive: &primitive, primitive_sites: &primitive_sites, epoch_global, not_callable_global,
        callee_sites: &callee_sites, instance_sites: &instance_sites };
    code.function(&emit_function(ir, Entry::Eval, &context, None, &mut data)?);
    for (index, body) in bodies.iter().enumerate() {
        functions.function(layout.body_types[index]);
        code.function(&if body.primitive.is_some() { data.positions.push(Vec::new()); primitive::bridge(index, &context) }
            else { emit_function(&body.function, Entry::Method(index), &context, None, &mut data)? });
    }
    for dispatcher in &dispatchers {
        let definition = layout.general(dispatcher);
        functions.function(runtime_abi::SPREAD);
        data.positions.push(Vec::new());
        code.function(&emit_spread(definition, &context));
    }
    for body in &futures {
        functions.function(runtime_abi::INVOKE);
        code.function(&emit_function(&body.continuation.function, Entry::Future,
            &context, Some(&body.continuation), &mut data)?);
    }
    for extra in &layout.extras {
        match *extra {
            Extra::Spread(definition) => {
                functions.function(runtime_abi::SPREAD);
                data.positions.push(Vec::new());
                code.function(&emit_spread(&layout.definitions[definition], &context));
            }
            Extra::Adapter { definition, arity } => {
                functions.function(runtime_abi::CALL + arity as u32);
                data.positions.push(Vec::new());
                code.function(&emit_adapter(&layout.definitions[definition], arity, &context));
            }
            Extra::Primitive(body) => {
                functions.function(primitive.entries[bodies[body].primitive.as_ref().expect("primitive entry")]);
                code.function(&emit_function(&bodies[body].function, Entry::Primitive(body), &context, None, &mut data)?);
            }
        }
    }
    // Each definition's code struct: an immutable global with a constant
    // initializer, after the imported cells and sentinels (ADR-0004).
    let mut code_globals = GlobalSection::new();
    if core.is_some() {
        crate::portable::core_bindings::define_cells(&globals, cell_base, &mut code_globals, &mut exports);
    }
    for (definition_index, definition) in layout.definitions.iter().enumerate() {
        let mut init = match &definition.name {
            Some(name) => {
                let mut init: Vec<_> = name.iter().map(|unit| Instruction::I32Const(i32::from(*unit))).collect();
                init.push(Instruction::ArrayNewFixed { array_type_index: runtime_abi::STRING, array_size: name.len() as u32 });
                init
            }
            None => vec![runtime_abi::sentinel_in(runtime_abi::NIL, 0)],
        };
        init.extend(definition.entries.iter().map(|entry| Instruction::RefFunc(*entry)));
        let minimum = definition.methods.iter().map(|&(_, arity, variadic)| arity - usize::from(variadic)).min().unwrap_or(0);
        let maximum = if definition.methods.iter().any(|method| method.2) {
            -1
        } else {
            definition.methods.iter().map(|method| method.1 as i32).max().unwrap_or(0)
        };
        init.extend([
            Instruction::RefFunc(definition.spread),
            Instruction::I32Const(minimum as i32),
            Instruction::I32Const(maximum),
        ]);
        for method in &primitive.shapes[definition_index].0 {
            let body = definition.methods.iter().find(|(_, arity, variadic)|
                *arity == method.signature.parameters.len() && *variadic == method.variadic).expect("primitive method").0;
            init.push(Instruction::RefFunc(layout.primitive_entries[body].expect("primitive entry")));
        }
        init.push(Instruction::StructNew(primitive.code_type(definition_index)));
        code_globals.global(
            GlobalType { val_type: runtime_abi::code_type(), mutable: false, shared: false },
            &ConstExpr::extended(init),
        );
    }
    // Owned var slots, set by each linked definition, and each defined
    // definition's code struct and entries, exported for later fragments.
    for slot in &owned_slots {
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::extended([runtime_abi::sentinel_in(runtime_abi::NIL, 0)]),
        );
        exports.export(&format!("slot.{slot}"), ExportKind::Global, links.slots[slot]);
    }
    for _ in &field_site_list {
        // The site's cache, a struct of its own (#378).
        code_globals.global(
            GlobalType {
                val_type: ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::NAMED_SITE) }),
                mutable: false,
                shared: false,
            },
            &ConstExpr::extended(runtime_abi::named_site_initializer()),
        );
    }
    for _ in &method_site_list {
        for _ in 0..PROTOCOL_SITE_WAYS {
            for ty in [VALUE, VALUE] {
                code_globals.global(
                    GlobalType { val_type: ty, mutable: true, shared: false },
                    &ConstExpr::extended([runtime_abi::sentinel_in(runtime_abi::NIL, 0)]),
                );
            }
            code_globals.global(
                GlobalType { val_type: ValType::I32, mutable: true, shared: false },
                &ConstExpr::i32_const(-1),
            );
        }
    }
    for (_, k) in call_site_list.iter().flat_map(|(_, k, ways)| std::iter::repeat_n(k, *ways as usize)).map(|k| ((), k)) {
        // One of the site's last callees, and its entry for k arguments
        // (#378). Each starts with nil and the fallback entry, which calls
        // `call-k` and so is right for any callee.
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
        );
        let fallback = names.iter().position(|name| *name == runtime_abi::CALL_FALLBACK_EXPORTS[*k as usize]).expect("call fallback");
        code_globals.global(
            GlobalType {
                val_type: ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::CALL + k) }),
                mutable: true,
                shared: false,
            },
            &ConstExpr::ref_func(fallback as u32),
        );
    }
    for _ in &keyword_cache_list {
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
        );
    }
    for units in &literal_list {
        let (ty, init) = literal_global(units);
        code_globals.global(ty, &init);
    }
    // A lazy cache roots the exact object in its owning module instance. Failed
    // construction leaves null; no external binding cells or history are added.
    for _ in 0..exact_literal_sites.len() {
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
        );
    }
    for _ in 0..2 * construct_site_list.len() + 3 * instance_site_list.len() {
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
        );
    }
    for _ in &native_site_list {
        // Protocol fn, kind, epoch, implementation; null matches no fn.
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
        );
        for _ in 0..2 {
            code_globals.global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }, &ConstExpr::i32_const(-1));
        }
        code_globals.global(
            GlobalType { val_type: VALUE, mutable: true, shared: false },
            &ConstExpr::extended([runtime_abi::sentinel_in(runtime_abi::NIL, 0)]),
        );
    }
    for (_, n) in &object_call_site_list {
        // The site's last method and its function, null to match none, and
        // that function's entry for this, then n arguments (#462).
        for _ in 0..2 {
            code_globals.global(
                GlobalType { val_type: VALUE, mutable: true, shared: false },
                &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
            );
        }
        code_globals.global(
            GlobalType {
                val_type: ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(runtime_abi::CALL + n + 1) }),
                mutable: true,
                shared: false,
            },
            &ConstExpr::ref_null(HeapType::Concrete(runtime_abi::CALL + n + 1)),
        );
    }
    for (_, shape, arity) in &primitive_site_list {
        let entry = primitive.entries[shape.fixed(*arity).expect("primitive call signature")];
        code_globals.global(GlobalType { val_type: ValType::Ref(RefType { nullable: true,
            heap_type: HeapType::Concrete(entry) }), mutable: true, shared: false },
            &ConstExpr::ref_null(HeapType::Concrete(entry)));
    }
    if rest_site.is_some() {
        // The rest sequence constructor and admitted descriptor.
        for _ in 0..2 {
            code_globals.global(
                GlobalType { val_type: VALUE, mutable: true, shared: false },
                &ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }),
            );
        }
    }
    for (definition, global, layout_index) in &defined_code {
        exports.export(&format!("link.{definition}.code"), ExportKind::Global, *global);
        for (k, entry) in links.entries[definition].iter().enumerate() {
            exports.export(&format!("link.{definition}.{k}"), ExportKind::Func, *entry);
        }
        for (body, arity, variadic) in &layout.definitions[*layout_index].methods {
            if !*variadic && let Some(entry) = layout.primitive_entries[*body] {
                exports.export(&format!("link.{definition}.{arity}.typed"), ExportKind::Func, entry);
            }
        }
    }
    let mut elements = ElementSection::new();
    let defined = bodies.len() + dispatchers.len() + futures.len() + layout.extras.len();
    if defined > 0 {
        let indices = (0..defined)
            .map(|i| u32::try_from(names.len() + 1 + i).map_err(|_| fail("Too many functions")))
            .collect::<Result<Vec<_>, _>>()?;
        elements.declared(Elements::Functions(Cow::Owned(indices)));
    }
    let start = if let Some(plan) = core {
        let start = plan.initialize(&names, &globals, cell_base, sentinels, &mut code_globals, &mut types, &mut functions, &mut exports, &mut code)?;
        plan.cells = globals;
        Some(start)
    } else { None };
    let mut module = Module::new();
    module
        .section(&runtime_abi::Manifest::default().section())
        .section(&types)
        .section(&imports)
        .section(&functions);
    if !code_globals.is_empty() {
        module.section(&code_globals);
    }
    module.section(&exports);
    if let Some(start) = start { module.section(&start); }
    if defined > 0 {
        module.section(&elements);
    }
    if !data.segments.is_empty() {
        module.section(&DataCountSection { count: data.segments.len() as u32 });
    }
    module.section(&code);
    if !data.segments.is_empty() {
        let mut segments = DataSection::new();
        for segment in &data.segments {
            segments.passive(segment.iter().copied());
        }
        module.section(&segments);
    }
    // Function names for profilers and backtraces, only when asked for
    // (SUSS_FUNCTION_NAMES): imports by export, then eval, closure bodies by
    // their arity names, dispatchers, futures and the layout's extras (#443).
    if runtime_abi::function_names_wanted() {
        let mut map = wasm_encoder::NameMap::new();
        let text = |units: &Option<Vec<u16>>| units.as_ref().map(|units| String::from_utf16_lossy(units));
        let mut index = 0u32;
        for name in &names {
            map.append(index, &format!("suss.runtime/{name}"));
            index += 1;
        }
        map.append(index, "eval");
        index += 1;
        for (position, body) in bodies.iter().enumerate() {
            let name = text(&body.arity_name).or_else(|| text(&body.display_name)).filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("fn#{position}@{}..{}", body.function.span.start, body.function.span.end));
            map.append(index, &format!("{name}/{}{}", body.arity, if body.variadic { "+" } else { "" }));
            index += 1;
        }
        for (position, dispatcher) in dispatchers.iter().enumerate() {
            let name = text(&dispatcher.arity_name).or_else(|| text(&dispatcher.display_name)).unwrap_or_else(|| format!("fn#{position}"));
            map.append(index, &format!("{name}/spread"));
            index += 1;
        }
        for position in 0..futures.len() {
            map.append(index, &format!("future#{position}"));
            index += 1;
        }
        for extra in &layout.extras {
            let (definition, label) = match *extra {
                Extra::Spread(definition) => (definition, "spread".to_string()),
                Extra::Adapter { definition, arity } => (definition, format!("adapter{arity}")),
                Extra::Primitive(body) => (layout.body_definitions[body], format!("primitive{}", bodies[body].arity)),
            };
            let name = text(&layout.definitions[definition].name).unwrap_or_else(|| format!("def#{definition}"));
            map.append(index, &format!("{name}/{label}"));
            index += 1;
        }
        let mut section = wasm_encoder::NameSection::new();
        section.functions(&map);
        module.section(&section);
    } else if let Some(origin) = trace {
        let text = |units: &Option<Vec<u16>>| units.as_ref().map(|units| String::from_utf16_lossy(units));
        // A top-level form's body is a closure under its `*ns*` binding.
        let top_level = ir.blocks.iter().flat_map(|block| &block.instructions).find_map(|inst| match &inst.operation {
            Operation::MakeClosure { body, .. } => Some(std::ptr::from_ref::<ClosureBody>(body)),
            _ => None,
        });
        let name = |index: usize| if Some(std::ptr::from_ref(bodies[index])) == top_level { None } else {
            Some(text(&layout.definitions[layout.body_definitions[index]].name).unwrap_or_default())
        };
        let functions = std::iter::once(None)
            .chain((0..bodies.len()).map(name))
            .chain(dispatchers.iter().map(|_| Some(String::new())))
            .chain(futures.iter().map(|_| Some(String::new())))
            .chain(layout.extras.iter().map(|extra| match *extra {
                Extra::Primitive(body) => name(body),
                _ => Some(String::new()),
            }));
        let mut map = wasm_encoder::NameMap::new();
        for ((index, function), positions) in (names.len() as u32..).zip(functions).zip(&data.positions) {
            if let Some(encoded) = trace::encode(function.as_deref(), origin, positions) {
                map.append(index, &encoded);
            }
        }
        let mut section = wasm_encoder::NameSection::new();
        section.functions(&map);
        module.section(&section);
    }
    let bytes = module.finish();
    runtime_abi::verify_artifact(&bytes, &runtime_abi::Manifest::default()).map_err(|message| {
        Diagnostic {
            span: ir.span.clone(),
            message,
        }
    })?;
    wasmparser::Validator::new()
        .validate_all(&bytes)
        .map_err(|error| Diagnostic {
            span: ir.span.clone(),
            message: format!("Generated fragment failed validation: {error}"),
        })?;
    Ok(bytes)
}

/// Literal loads go to eqref locals. Keeping these globals abstract avoids
/// resolving a concrete heap type for each GC root. Only the call guard
/// consumes a string global directly as a typed LANGUAGE_ERROR field.
fn literal_global(units: &[u16]) -> (GlobalType, ConstExpr) {
    let lazy = units.len() > SMALL_LITERAL;
    let val_type = if units.iter().copied().eq(NOT_CALLABLE.encode_utf16()) {
        ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::STRING) })
    } else {
        VALUE
    };
    let init = if lazy {
        ConstExpr::ref_null(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq })
    } else {
        let mut init: Vec<_> = units.iter().map(|unit| Instruction::I32Const(i32::from(*unit))).collect();
        init.push(Instruction::ArrayNewFixed { array_type_index: runtime_abi::STRING, array_size: units.len() as u32 });
        ConstExpr::extended(init)
    };
    (GlobalType { val_type, mutable: lazy, shared: false }, init)
}
