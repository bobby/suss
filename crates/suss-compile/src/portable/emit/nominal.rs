use super::*;

use Instruction::*;

impl FunctionPlan<'_> {
    pub(super) fn nominal(&self, function: &mut Function, inst: &ir::Instruction,
        operation: &Nominal, arguments: &[ir::ValueId]) {
        let Self { context, ir, locals, offset, field_index_local, method_local, long_locals,
            storage_locals, object_local, view_of, fields_of, descriptors_of, metadata_result_used, .. } = *self;
        let Context { links, field_sites, length_sites, method_sites, instance_sites, construct_sites,
            native_sites, object_call_sites, keyword_caches, literals, epoch_global, .. } = *context;
        let sentinels = context.globals.len() as u32;
        let index = |name: &str| context.index(name);
        match operation {
            Nominal::MapEntryType => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("map-entry-type-register")));
            }
            Nominal::ScalarVectorGuard | Nominal::ScalarMapEntryGuard => {
                // Reuse the construction-site cache allocation; a
                // scalar guard needs only its first slot. Store only
                // successful admissions. The helper rechecks current
                // canonical registration even when this key matches.
                let site = construct_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let ctor = arguments[0].0 as u32 + offset;
                function.instruction(&LocalGet(ctor)).instruction(&GlobalGet(site))
                    .instruction(&Call(index(if *operation == Nominal::ScalarVectorGuard { "scalar-vector-guard" } else { "scalar-map-entry-guard" })))
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&LocalGet(ctor)).instruction(&GlobalSet(site))
                    .instruction(&I32Const(1)).instruction(&Else)
                    .instruction(&I32Const(0)).instruction(&End);
            }
            Nominal::IsUndefined => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::UNDEFINED, sentinels))
                    .instruction(&RefEq);
            }
            Nominal::IsBoolean => {
                for sentinel in [runtime_abi::FALSE, runtime_abi::TRUE] {
                    function.instruction(&LocalGet(arguments[0].0 as u32 + offset))
                        .instruction(&runtime_abi::sentinel_in(sentinel, sentinels))
                        .instruction(&RefEq);
                }
                function.instruction(&I32Or);
            }
            // Object doubles compare by actual reference. Source primitive
            // floating expressions have already been boxed at each use;
            // integral and UTF-16 scalar identity keeps its platform rules.
            Nominal::Identical => {
                let [a, b] = [arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset];
                // Canonical small integers and identical references avoid
                // the runtime helper. Distinct doubles are never identical.
                // Distinct native proxies authenticate the actual source object.
                let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                let by_value = |function: &mut Function| {
                    function
                        .instruction(&LocalGet(a))
                        .instruction(&LocalGet(b))
                        .instruction(&Call(index("identical-value")))
                        .instruction(&runtime_abi::sentinel_in(runtime_abi::TRUE, sentinels))
                        .instruction(&RefEq);
                };
                let by_capability = |function: &mut Function| {
                    function.instruction(&LocalGet(a)).instruction(&LocalGet(b))
                        .instruction(&Call(index("native-identical-test")));
                };
                function
                    .instruction(&LocalGet(a))
                    .instruction(&RefTestNonNull(i31))
                    .instruction(&LocalGet(b))
                    .instruction(&RefTestNonNull(i31))
                    .instruction(&I32Or)
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&LocalGet(a))
                    .instruction(&LocalGet(b))
                    .instruction(&RefEq)
                    .instruction(&Else)
                    .instruction(&LocalGet(a))
                    .instruction(&LocalGet(b))
                    .instruction(&RefEq)
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&I32Const(1))
                    .instruction(&Else)
                    .instruction(&LocalGet(a))
                    .instruction(&RefIsNull)
                    .instruction(&LocalGet(b))
                    .instruction(&RefIsNull)
                    .instruction(&I32Or)
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&I32Const(0))
                    .instruction(&Else)
                    .instruction(&LocalGet(a))
                    .instruction(&RefTestNonNull(HeapType::Concrete(7)))
                    .instruction(&If(BlockType::Result(ValType::I32)));
                by_capability(function);
                function.instruction(&Else);
                for (index, ty) in [runtime_abi::LONG, runtime_abi::STRING].into_iter().enumerate() {
                    function.instruction(&LocalGet(a)).instruction(&RefTestNonNull(HeapType::Concrete(ty)));
                    if index > 0 {
                        function.instruction(&I32Or);
                    }
                }
                function.instruction(&If(BlockType::Result(ValType::I32)));
                by_value(function);
                function.instruction(&Else);
                by_capability(function);
                function
                    .instruction(&End)
                    .instruction(&End)
                    .instruction(&End)
                    .instruction(&End)
                    .instruction(&End);
            }
            // The runtime predicates' own tests, inline: never a mutable
            // public cell, and no closure call on core's hot paths (#286).
            // Arguments are already evaluated once in source order.
            Nominal::IsBigInteger => {
                let value = arguments[0].0 as u32 + offset;
                function.instruction(&LocalGet(value)).instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::BIGINT)))
                    .instruction(&If(BlockType::Result(ValType::I32)))
                    .instruction(&LocalGet(value)).instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::BIGINT)))
                    .instruction(&StructGet { struct_type_index: runtime_abi::BIGINT, field_index: 3 })
                    .instruction(&Else).instruction(&I32Const(0)).instruction(&End);
            }
            Nominal::IsRatio => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::RATIO)));
            }
            Nominal::DecimalCoerce => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset));
                function.instruction(&Call(index("decimal-coerce")));
            }
            Nominal::DecimalNew => {
                for value in arguments { function.instruction(&LocalGet(value.0 as u32 + offset)); }
                function.instruction(&Call(index("decimal-from-integer")));
            }
            Nominal::IsMathContext => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset));
                function.instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::MATH_CONTEXT)));
            }
            Nominal::IsDecimal => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset));
                function.instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::DECIMAL)));
            }
            Nominal::IsBigInt => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::BIGINT)));
            }
            Nominal::IsNumber => {
                for instruction in runtime_abi::number_test(arguments[0].0 as u32 + offset) {
                    function.instruction(&instruction);
                }
            }
            Nominal::Satisfies if method_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // Inline cache (#361): a user object's marker test
                // depends only on its descriptor and the protocol
                // epoch, so a site keeps two descriptors and
                // answers. Other values take the runtime's test.
                let cache = method_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let (marker, object) = (arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset);
                let descriptor = [LocalGet(object), RefCastNonNull(HeapType::Concrete(7)),
                    StructGet { struct_type_index: 7, field_index: 0 }];
                function
                    .instruction(&LocalGet(object))
                    .instruction(&RefTestNonNull(HeapType::Concrete(7)))
                    .instruction(&If(BlockType::Result(ValType::I32)));
                protocol_site_lookup(function, cache, epoch_global, &descriptor,
                    &[LocalGet(marker), LocalGet(object),
                        Call(index("protocol-marker-satisfies")), RefI31]);
                function
                    .instruction(&RefCastNonNull(HeapType::I31))
                    .instruction(&I31GetU)
                    .instruction(&Else)
                    .instruction(&LocalGet(marker))
                    .instruction(&LocalGet(object))
                    .instruction(&Call(index("protocol-marker-satisfies")))
                    .instruction(&End);
            }
            Nominal::MethodGet if method_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // Inline cache (#355): the same descriptor at the
                // same protocol epoch has the same method; any
                // method table write since bumps the epoch.
                let cache = method_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let (descriptor, key) = (arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset);
                protocol_site_lookup(function, cache, epoch_global,
                    &[LocalGet(descriptor)], &[LocalGet(descriptor), LocalGet(key),
                        Call(index("protocol-class-method-get"))]);
            }
            Nominal::NativeMethodGet => {
                // Inline cache (#445): the same protocol fn and
                // receiver kind at the same protocol epoch have
                // the same implementation; extending a kind writes
                // a closure property, which bumps the epoch.
                let cache = native_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let (protocol, receiver) = (arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset);
                function
                    .instruction(&LocalGet(receiver))
                    .instruction(&Call(index("protocol-native-kind")))
                    .instruction(&LocalSet(field_index_local))
                    .instruction(&LocalGet(protocol))
                    .instruction(&GlobalGet(cache))
                    .instruction(&RefEq)
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&GlobalGet(cache + 1))
                    .instruction(&I32Eq)
                    .instruction(&I32And)
                    .instruction(&GlobalGet(cache + 2))
                    .instruction(&GlobalGet(epoch_global))
                    .instruction(&I32Eq)
                    .instruction(&I32And)
                    .instruction(&If(BlockType::Result(VALUE)))
                    .instruction(&GlobalGet(cache + 3))
                    .instruction(&Else)
                    .instruction(&LocalGet(protocol))
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&Call(index("protocol-native-method")))
                    .instruction(&GlobalSet(cache + 3))
                    .instruction(&LocalGet(protocol))
                    .instruction(&GlobalSet(cache))
                    .instruction(&LocalGet(field_index_local))
                    .instruction(&GlobalSet(cache + 1))
                    .instruction(&GlobalGet(epoch_global))
                    .instruction(&GlobalSet(cache + 2))
                    .instruction(&GlobalGet(cache + 3))
                    .instruction(&End);
            }
            Nominal::CoreNamedGet if field_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // Inline cache (#361): the same descriptor as last
                // time reads the cached field; another looks its
                // field up and caches it; anything else, or a name
                // that isn't a field, takes the full lookup.
                let site = (ir as *const IrFunction as usize, inst.result.0 as u32);
                let cache = field_sites[&site];
                let (object, name) = (arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset);
                // A string's length is its array's (#361).
                let length = length_sites.contains(&site);
                if length {
                    function
                        .instruction(&LocalGet(object))
                        .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::STRING)))
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&LocalGet(object))
                        .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::STRING)))
                        .instruction(&ArrayLen)
                        .instruction(&LocalTee(field_index_local))
                        .instruction(&I32Const(0x3fff_ffff))
                        .instruction(&I32LeU)
                        .instruction(&If(BlockType::Result(VALUE)))
                        .instruction(&LocalGet(field_index_local))
                        .instruction(&RefI31)
                        .instruction(&Else)
                        .instruction(&LocalGet(object))
                        .instruction(&LocalGet(name))
                        .instruction(&Call(index("named-property-get")))
                        .instruction(&End)
                        .instruction(&Else);
                }
                // The site's cached field, read inline when the
                // object has the site's descriptor (#445), as
                // named-site-get reads it; anything else, a
                // method among them, takes the runtime's read
                // (#378).
                let storage = storage_locals + 6;
                let site = |field| [GlobalGet(cache), StructGet { struct_type_index: runtime_abi::NAMED_SITE, field_index: field }];
                let object_type = RefType { nullable: false, heap_type: HeapType::Concrete(7) };
                let mut code = vec![Block(BlockType::Result(VALUE)), Block(BlockType::Empty)];
                if let Some(descriptor) = descriptors_of.get(&(arguments[0].0 as u32)) {
                    code.extend([LocalGet(fields_of[&(arguments[0].0 as u32)]),
                        BrOnNull(0), LocalSet(storage), LocalGet(*descriptor)]);
                } else {
                code.extend([
                    Block(BlockType::Result(ValType::Ref(object_type))),
                    LocalGet(object),
                    BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: object_type },
                    Drop,
                    Br(1),
                    End,
                    StructGet { struct_type_index: 7, field_index: 1 },
                    LocalSet(storage),
                    LocalGet(object),
                    RefCastNonNull(HeapType::Concrete(7)),
                    StructGet { struct_type_index: 7, field_index: 0 },
                ]);
                }
                code.extend(site(runtime_abi::SITE_DESCRIPTOR));
                code.extend([RefEq, I32Eqz, BrIf(0)]);
                code.extend(site(runtime_abi::SITE_SLOT));
                code.extend([LocalTee(field_index_local), I32Const(0), I32LtS, BrIf(0)]);
                code.extend([LocalGet(field_index_local), LocalGet(storage), ArrayLen, I32GeU, BrIf(0)]);
                code.extend([LocalGet(storage), LocalGet(field_index_local), ArrayGet(runtime_abi::ARGS), Br(1), End]);
                code.extend([GlobalGet(cache), LocalGet(object), LocalGet(name), Call(index("named-site-get")), End]);
                for instruction in &code {
                    function.instruction(instruction);
                }
                if length {
                    function.instruction(&End);
                }
            }
            Nominal::NamedGet if field_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // A user read (#462): a source object of the site's
                // descriptor, for the caller the site was filled
                // for, reads its cached field, or its method at the
                // site's epoch, inline; anything else takes the
                // runtime's cached read, which runs the guards.
                let cache = field_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let [owner, name, caller] = [0, 1, 2].map(|i| arguments[i].0 as u32 + offset);
                let site = |field| [GlobalGet(cache), StructGet { struct_type_index: runtime_abi::NAMED_SITE, field_index: field }];
                let object_type = RefType { nullable: false, heap_type: HeapType::Concrete(7) };
                let mut code = vec![
                    Block(BlockType::Result(VALUE)),
                    Block(BlockType::Empty),
                    Block(BlockType::Result(ValType::Ref(object_type))),
                    LocalGet(owner),
                    BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: object_type },
                    Drop,
                    Br(1),
                    End,
                    LocalSet(object_local),
                    LocalGet(caller),
                ];
                code.extend(site(runtime_abi::SITE_OWNER_VALUE));
                code.extend([RefEq, I32Eqz, BrIf(0), LocalGet(object_local), StructGet { struct_type_index: 7, field_index: 0 }]);
                code.extend(site(runtime_abi::SITE_DESCRIPTOR));
                code.extend([RefEq, I32Eqz, BrIf(0)]);
                code.extend(site(runtime_abi::SITE_SLOT));
                code.extend([LocalTee(field_index_local), I32Const(0), I32GeS, If(BlockType::Empty),
                    LocalGet(field_index_local), LocalGet(object_local), StructGet { struct_type_index: 7, field_index: 1 },
                    ArrayLen, I32GeU, BrIf(1),
                    LocalGet(object_local), StructGet { struct_type_index: 7, field_index: 1 },
                    LocalGet(field_index_local), ArrayGet(runtime_abi::ARGS), Br(2), End]);
                code.extend(site(runtime_abi::SITE_EPOCH));
                code.extend([GlobalGet(epoch_global), I32Ne, BrIf(0)]);
                code.extend(site(runtime_abi::SITE_METHOD));
                code.extend([Br(1), End, GlobalGet(cache), LocalGet(owner), LocalGet(name), LocalGet(caller),
                    Call(index("user-named-site-get")), End]);
                for instruction in &code {
                    function.instruction(instruction);
                }
            }
            Nominal::CoreNamedSet if field_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // The runtime's admitted descriptor/slot hit, inline.
                // Operands have already run, including a RHS that
                // can reenter this site and replace its cache.
                let cache = field_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let [object, name, value] = [0, 1, 2].map(|i| arguments[i].0 as u32 + offset);
                let site = |field| [GlobalGet(cache), StructGet { struct_type_index: runtime_abi::NAMED_SITE, field_index: field }];
                let object_type = RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::OBJECT) };
                let mut code = vec![Block(BlockType::Result(VALUE)), Block(BlockType::Empty)];
                if let Some(descriptor) = descriptors_of.get(&(arguments[0].0 as u32)) {
                    code.extend([LocalGet(fields_of[&(arguments[0].0 as u32)]),
                        BrOnNull(0), LocalSet(storage_locals + 6), LocalGet(*descriptor)]);
                } else {
                    code.extend([Block(BlockType::Result(ValType::Ref(object_type))),
                        LocalGet(object),
                        BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: object_type },
                        Drop, Br(1), End, LocalSet(object_local),
                        LocalGet(object_local), StructGet { struct_type_index: runtime_abi::OBJECT, field_index: 0 }]);
                }
                code.extend(site(runtime_abi::SITE_DESCRIPTOR));
                code.extend([RefEq, I32Eqz, BrIf(0)]);
                code.extend(site(runtime_abi::SITE_SLOT));
                code.extend([LocalTee(field_index_local), I32Const(0), I32LtS, BrIf(0)]);
                if descriptors_of.contains_key(&(arguments[0].0 as u32)) {
                    code.push(LocalGet(storage_locals + 6));
                } else {
                    code.extend([LocalGet(object_local), StructGet { struct_type_index: runtime_abi::OBJECT, field_index: 1 }]);
                }
                code.extend([LocalTee(storage_locals + 6), ArrayLen, LocalGet(field_index_local), I32LeU, BrIf(0),
                    LocalGet(storage_locals + 6), LocalGet(field_index_local), LocalGet(value), ArraySet(runtime_abi::ARGS),
                    LocalGet(value), Br(1), End, GlobalGet(cache), LocalGet(object),
                    LocalGet(name), LocalGet(value), Call(index("named-site-set")), End]);
                for instruction in code { function.instruction(&instruction); }
            }
            Nominal::IsKeyword => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("keyword-test")));
            }
            Nominal::AllSmallIntegers => {
                for (k, argument) in arguments.iter().enumerate() {
                    function
                        .instruction(&LocalGet(argument.0 as u32 + offset))
                        .instruction(&RefTestNonNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 }));
                    if k > 0 {
                        function.instruction(&I32And);
                    }
                }
            }
            Nominal::NumberHash if locals.of(inst.result) == unboxed::Repr::Long => {
                // The hash, raw (#387): Murmur3 of an i31 inline,
                // and anything else through `number-hash`.
                let value = arguments[0].0 as u32 + offset;
                let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                let [wide, _, _] = long_locals;
                function
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(i31))
                    .instruction(&If(BlockType::Result(ValType::I64)))
                    .instruction(&LocalGet(value))
                    .instruction(&RefCastNonNull(i31))
                    .instruction(&I31GetS)
                    .instruction(&I64ExtendI32S)
                    .instruction(&LocalSet(wide));
                for instruction in runtime_abi::hash_long_in(wide, field_index_local) {
                    function.instruction(&instruction);
                }
                function
                    .instruction(&I64ExtendI32S)
                    .instruction(&Else)
                    .instruction(&LocalGet(value))
                    .instruction(&Call(index("number-hash")))
                    .instruction(&LocalTee(method_local))
                    .instruction(&RefTestNonNull(i31))
                    .instruction(&If(BlockType::Result(ValType::I64)))
                    .instruction(&LocalGet(method_local))
                    .instruction(&RefCastNonNull(i31))
                    .instruction(&I31GetS)
                    .instruction(&I64ExtendI32S)
                    .instruction(&Else)
                    .instruction(&LocalGet(method_local))
                    .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::LONG)))
                    .instruction(&StructGet { struct_type_index: runtime_abi::LONG, field_index: 0 })
                    .instruction(&End)
                    .instruction(&End);
            }
            Nominal::NumberHash => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("number-hash")));
            }
            Nominal::IsObject => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(7)));
            }
            Nominal::SameReference => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&RefEq);
            }
            Nominal::IsLongValue => {
                let value = arguments[0].0 as u32 + offset;
                function
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 }))
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::LONG)))
                    .instruction(&I32Or);
            }
            Nominal::PackedGet(kind) | Nominal::PackedSet(kind) => {
                // A hinted aget or aset (#389). The array is cast
                // to a packed array of the hinted kind, as
                // Clojure's hint is a checked cast, so a wrong hint
                // throws (as #385's `^long` parameters do). The
                // element is then read or written inline for an
                // index in range, raw (#387) when its local is;
                // any other index takes the generic path, which
                // reports a bad index as before.
                let set = matches!(operation, Nominal::PackedSet(_));
                let kind = *kind;
                let array = arguments[0].0 as u32 + offset;
                let position = arguments[1];
                // An object array's storage is the args array (#378).
                let storage = if kind == 6 { runtime_abi::ARGS } else { runtime_abi::PACKED_STORAGE + kind as u32 };
                let typed = storage_locals + kind as u32;
                let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                let cast = |heap_type| BrOnCastFail {
                    relative_depth: 0,
                    from_ref_type: wasm_encoder::RefType::EQREF,
                    to_ref_type: wasm_encoder::RefType { nullable: false, heap_type },
                };
                let [wide, _, _] = long_locals;
                // Doubles and floats read as doubles; the rest as longs.
                let floating = matches!(kind, 3 | 5);
                // An object array's element is a value (#378).
                let object = kind == 6;
                let element_type = if object { VALUE } else if floating { ValType::F64 } else { ValType::I64 };
                let name = runtime_abi::packed_kind_name(kind);
                let article = if name.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
                let message = format!("{} ^{name}s requires {article} {name} array", if set { "aset" } else { "aget" });
                // An aset whose value is raw returns it raw.
                let raw_result = set && locals.of(inst.result) != unboxed::Repr::Boxed;
                let result = if !set {
                    element_type
                } else if raw_result {
                    locals.of(inst.result).val_type().expect("raw aset result")
                } else {
                    VALUE
                };
                // The access runs inside the cast's success block,
                // where the storage local, non-nullable, is set.
                let mut code = vec![Block(BlockType::Result(result)), Block(BlockType::Result(VALUE))];
                if let Some(view) = view_of.get(&(inst.result.0 as u32)) {
                    // The loop's view of the array (#389): null
                    // when it isn't of this kind, which throws.
                    code.extend([LocalGet(*view), RefIsNull, If(BlockType::Empty), LocalGet(array), Br(1), End,
                        LocalGet(*view), RefAsNonNull, LocalSet(typed)]);
                } else {
                    code.extend([LocalGet(array),
                        cast(HeapType::Concrete(runtime_abi::PACKED)),
                        StructGet { struct_type_index: runtime_abi::PACKED, field_index: 0 },
                        cast(HeapType::Concrete(storage)), LocalSet(typed)]);
                }
                // The inline path, or out to the generic one.
                code.extend([Block(BlockType::Result(result)), Block(BlockType::Empty)]);
                match locals.of(position) {
                    unboxed::Repr::Long | unboxed::Repr::MaybeLong => {
                        // Unsigned, so a negative index is out of range.
                        if locals.of(position).maybe() {
                            code.extend([LocalGet(locals.valid(position)), I32Eqz, BrIf(0)]);
                        }
                        let raw = locals.raw(position);
                        code.extend([LocalGet(raw), I32WrapI64, LocalSet(field_index_local),
                            LocalGet(typed), ArrayLen, I64ExtendI32U, LocalGet(raw), I64LeU, BrIf(0)]);
                    }
                    _ => {
                        let boxed = position.0 as u32 + offset;
                        code.extend([LocalGet(boxed), RefTestNonNull(i31), I32Eqz, BrIf(0),
                            LocalGet(boxed), RefCastNonNull(i31), I31GetS, LocalTee(field_index_local),
                            LocalGet(typed), ArrayLen, I32GeU, BrIf(0)]);
                    }
                }
                let element = [LocalGet(typed), LocalGet(field_index_local)];
                if set {
                    let value = arguments[2];
                    let repr = locals.of(value);
                    let boxed = value.0 as u32 + offset;
                    match (kind, repr) {
                        // An object array takes any value (#378).
                        (6, _) => {
                            code.extend(element);
                            locals.push_boxed(&mut code, value);
                            code.push(ArraySet(storage));
                        }
                        // A raw value of the element's kind; an
                        // int takes only an i31's worth inline,
                        // as a boxed value does.
                        (2, unboxed::Repr::Long) => {
                            let raw = locals.raw(value);
                            code.extend([LocalGet(raw), I64Const(1 << 30), I64Add, I64Const(1 << 31), I64LtU, I32Eqz, BrIf(0)]);
                            code.extend(element);
                            code.extend([LocalGet(raw), I32WrapI64, ArraySet(storage)]);
                        }
                        (4, unboxed::Repr::Long) | (5, unboxed::Repr::Double) => {
                            code.extend(element);
                            code.extend([LocalGet(locals.raw(value)), ArraySet(storage)]);
                        }
                        (_, unboxed::Repr::Boxed) => {
                            match kind {
                                2 => {
                                    code.extend([LocalGet(boxed), RefTestNonNull(i31), I32Eqz, BrIf(0)]);
                                    code.extend(element);
                                    code.extend([LocalGet(boxed), RefCastNonNull(i31), I31GetS, ArraySet(storage)]);
                                }
                                4 => {
                                    code.extend([LocalGet(boxed), RefTestNonNull(i31), If(BlockType::Result(ValType::I64)),
                                        LocalGet(boxed), RefCastNonNull(i31), I31GetS, I64ExtendI32S, Else,
                                        LocalGet(boxed), RefTestNonNull(HeapType::Concrete(runtime_abi::LONG)), I32Eqz, BrIf(1),
                                        LocalGet(boxed), RefCastNonNull(HeapType::Concrete(runtime_abi::LONG)),
                                        StructGet { struct_type_index: runtime_abi::LONG, field_index: 0 }, End,
                                        LocalSet(wide)]);
                                    code.extend(element);
                                    code.extend([LocalGet(wide), ArraySet(storage)]);
                                }
                                _ => {
                                    code.extend([LocalGet(boxed), RefTestNonNull(HeapType::Concrete(runtime_abi::NUMBER)), I32Eqz, BrIf(0)]);
                                    code.extend(element);
                                    code.extend([LocalGet(boxed), RefCastNonNull(HeapType::Concrete(runtime_abi::NUMBER)),
                                        StructGet { struct_type_index: runtime_abi::NUMBER, field_index: 0 }, ArraySet(storage)]);
                                }
                            }
                        }
                        // Any other raw value takes the generic path.
                        _ => code.push(Br(0)),
                    }
                    if !matches!(code.last(), Some(Br(0))) {
                        if raw_result {
                            code.push(LocalGet(locals.raw(value)));
                        } else {
                            locals.push_boxed(&mut code, value);
                        }
                        code.push(Br(1));
                    }
                } else {
                    code.extend(element);
                    code.push(match kind {
                        0 | 1 => ArrayGetS(storage),
                        _ => ArrayGet(storage),
                    });
                    match kind {
                        0 | 1 | 2 => code.push(I64ExtendI32S),
                        3 => code.push(F64PromoteF32),
                        _ => {}
                    }
                    code.push(Br(1));
                }
                code.push(End);
                // The generic path: an index it converts, or one it
                // reports. A packed array's element is a long or a
                // double, by kind.
                for argument in arguments {
                    locals.push_boxed(&mut code, *argument);
                }
                code.push(Call(index(if set { "packed-array-set-3" } else { "packed-array-get-2" })));
                if raw_result {
                    code.extend([Drop, LocalGet(locals.raw(arguments[2]))]);
                }
                if !set && !object {
                    if floating {
                        code.extend([RefCastNonNull(HeapType::Concrete(runtime_abi::NUMBER)),
                            StructGet { struct_type_index: runtime_abi::NUMBER, field_index: 0 }]);
                    } else {
                        code.extend([LocalTee(method_local), RefTestNonNull(i31), If(BlockType::Result(ValType::I64)),
                            LocalGet(method_local), RefCastNonNull(i31), I31GetS, I64ExtendI32S, Else,
                            LocalGet(method_local), RefCastNonNull(HeapType::Concrete(runtime_abi::LONG)),
                            StructGet { struct_type_index: runtime_abi::LONG, field_index: 0 }, End]);
                    }
                }
                // Out of the cast's block; a wrong hint throws.
                code.extend([End, Br(1), End, Drop]);
                let error = |code: &mut Vec<Instruction<'static>>| {
                    code.extend(message.encode_utf16().map(|unit| I32Const(i32::from(unit))));
                    code.extend([ArrayNewFixed { array_type_index: runtime_abi::STRING, array_size: message.encode_utf16().count() as u32 },
                        Call(index("language-error-new")), Throw(0)]);
                };
                if object {
                    code.extend([LocalGet(array), Call(index("native-value-kind")),
                        I32Const(runtime_abi::native_values::OBJECT_ARRAY), I32Eq, If(BlockType::Empty)]);
                    for argument in arguments { locals.push_boxed(&mut code, *argument); }
                    code.push(Call(index(if set { "packed-array-set-3" } else { "packed-array-get-2" })));
                    if raw_result { code.extend([Drop, LocalGet(locals.raw(arguments[2]))]); }
                    code.extend([Br(1), End]);
                }
                error(&mut code);
                code.push(End);
                if !set && !object && locals.of(inst.result) == unboxed::Repr::Boxed {
                    // Resumable functions keep values boxed.
                    if floating {
                        code.push(StructNew(runtime_abi::NUMBER));
                    } else {
                        code.extend(runtime_abi::long_box_in(wide));
                    }
                }
                for instruction in code {
                    function.instruction(&instruction);
                }
            }
            Nominal::ChunkIndexAdd => {
                // Resumable code keeps checked long operands boxed.
                // The owned caller's bounds proof still applies.
                let mut code = runtime_abi::long_to_i64(arguments[0].0 as u32 + offset);
                code.extend(runtime_abi::long_to_i64(arguments[1].0 as u32 + offset));
                code.push(I64Add);
                code.extend(runtime_abi::long_box_in(long_locals[0]));
                for instruction in code { function.instruction(&instruction); }
            }
            Nominal::NumCheck => {
                let value = arguments[0].0 as u32 + offset;
                function.instruction(&LocalGet(value))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&RefEq)
                    .instruction(&LocalGet(value)).instruction(&Call(index("number-test")))
                    .instruction(&I32Or)
                    .instruction(&If(BlockType::Result(VALUE)))
                    .instruction(&LocalGet(value))
                    .instruction(&Else)
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("language-error-new")))
                    .instruction(&Throw(0)).instruction(&End);
            }
            Nominal::BoxDoubleObject => unreachable!("source primitive Object boxing was emitted above"),
            Nominal::LongCast | Nominal::DoubleCast | Nominal::UncheckedLongCast => {
                // The checked cast (#385): an i31 or a boxed long
                // (or double) inline, anything else through the
                // runtime's cast, which converts or throws. The
                // value is raw when its local is.
                let long = !matches!(operation, Nominal::DoubleCast);
                let fallback = match operation {
                    Nominal::LongCast => "number-cast-long",
                    Nominal::UncheckedLongCast => "number-cast-unchecked-long",
                    _ => "number-cast-double",
                };
                let value = arguments[0].0 as u32 + offset;
                let i31 = HeapType::Abstract { shared: false, ty: AbstractHeapType::I31 };
                let boxed = if long { runtime_abi::LONG } else { runtime_abi::NUMBER };
                let raw = if long { ValType::I64 } else { ValType::F64 };
                let read_box = |function: &mut Function| {
                    function
                        .instruction(&RefCastNonNull(HeapType::Concrete(boxed)))
                        .instruction(&StructGet { struct_type_index: boxed, field_index: 0 });
                };
                function
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(i31))
                    .instruction(&If(BlockType::Result(raw)))
                    .instruction(&LocalGet(value))
                    .instruction(&RefCastNonNull(i31))
                    .instruction(&I31GetS)
                    .instruction(&if long { I64ExtendI32S } else { F64ConvertI32S })
                    .instruction(&Else)
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(HeapType::Concrete(boxed)))
                    .instruction(&If(BlockType::Result(raw)))
                    .instruction(&LocalGet(value));
                read_box(function);
                function
                    .instruction(&Else)
                    .instruction(&LocalGet(value))
                    .instruction(&Call(index(fallback)));
                if long {
                    // The cast's result is an i31 or a long box.
                    function
                        .instruction(&LocalTee(method_local))
                        .instruction(&RefTestNonNull(i31))
                        .instruction(&If(BlockType::Result(ValType::I64)))
                        .instruction(&LocalGet(method_local))
                        .instruction(&RefCastNonNull(i31))
                        .instruction(&I31GetS)
                        .instruction(&I64ExtendI32S)
                        .instruction(&Else)
                        .instruction(&LocalGet(method_local));
                    read_box(function);
                    function.instruction(&End);
                } else {
                    read_box(function);
                }
                function.instruction(&End).instruction(&End);
                if locals.of(inst.result) == unboxed::Repr::Boxed {
                    // Resumable functions keep values boxed.
                    if long {
                        function.instruction(&LocalSet(long_locals[0]));
                        for instruction in runtime_abi::long_box_in(long_locals[0]) {
                            function.instruction(&instruction);
                        }
                    } else {
                        function.instruction(&StructNew(runtime_abi::NUMBER));
                    }
                }
            }
            Nominal::VectorNth => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("vector-nth")));
            }
            // A lookup calls map-lookup itself, with its mode and
            // the value for an absent key (#442).
            Nominal::ArrayMapGet | Nominal::MapContains | Nominal::MapGetOr => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&I32Const(i32::from(matches!(operation, Nominal::MapContains))));
                match arguments.get(2) {
                    Some(not_found) => function.instruction(&LocalGet(not_found.0 as u32 + offset)),
                    None => function.instruction(&RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq })),
                };
                function.instruction(&Call(index("map-lookup")));
            }
            Nominal::MapAssoc => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index("map-assoc")));
            }
            Nominal::HashMapTypes => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index("hash-map-type-register")));
            }
            Nominal::ChunkLongSum | Nominal::ChunkTypes | Nominal::ChunkNth | Nominal::ChunkAppend | Nominal::ChunkArray | Nominal::ChunkOffset | Nominal::ChunkSeq | Nominal::TransientVectorTypes | Nominal::TransientVectorAppend | Nominal::TransientMapTypes | Nominal::TransientMapAssoc | Nominal::TransientMapConj => {
                let mut code = vec![];
                for argument in arguments {
                    locals.push_boxed(&mut code, *argument);
                }
                code.push(Call(index(match operation {
                    Nominal::ChunkTypes => "chunk-types-register",
                    Nominal::ChunkLongSum => "chunk-long-sum",
                    Nominal::TransientVectorTypes => "transient-vector-types-register",
                    Nominal::TransientVectorAppend => "transient-vector-append",
                    Nominal::TransientMapTypes => "transient-map-types-register",
                    Nominal::TransientMapAssoc => "transient-map-assoc",
                    Nominal::TransientMapConj => "transient-map-conj",
                    Nominal::ChunkNth => "chunk-nth",
                    Nominal::ChunkArray => "chunk-array",
                    Nominal::ChunkOffset => "chunk-offset",
                    Nominal::ChunkSeq => "chunk-seq",
                    _ => "chunk-buffer-append",
                })));
                for instruction in code { function.instruction(&instruction); }
            }
            Nominal::StringHash => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("string-hash")));
            }
            Nominal::ObjectArrayCopy(backward) => {
                for argument in arguments {
                    let mut code = vec![];
                    locals.push_boxed(&mut code, *argument);
                    for instruction in code { function.instruction(&instruction); }
                }
                function.instruction(&Call(index(if *backward { "object-array-copy-backward" } else { "object-array-copy-forward" })));
            }
            Nominal::StringAppendLong => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("string-append-long")));
            }
            Nominal::IsDescriptor => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(6)));
            }
            Nominal::IsString => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::STRING)));
            }
            Nominal::IsClosure => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&RefTestNonNull(HeapType::Concrete(4)));
            }
            Nominal::BindCallable => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index("callable-bind")));
            }
            Nominal::CallableKeyRegister => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index("callable-key-register")));
            }
            // A direct link's closure (#360): read for a call, and
            // published when its definition runs.
            Nominal::DirectLinkRead(link) => {
                function.instruction(&GlobalGet(links.slots[&crate::portable::hir::link_parts(*link).0]));
            }
            Nominal::KeywordCacheGet(cache) => {
                function.instruction(&GlobalGet(keyword_caches[cache]));
            }
            Nominal::KeywordCacheEmpty(cache) => {
                function.instruction(&GlobalGet(keyword_caches[cache])).instruction(&RefIsNull);
            }
            Nominal::KeywordCacheSet(cache) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&GlobalSet(keyword_caches[cache]))
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset));
            }
            Nominal::KeywordIntern => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("keyword-intern")));
            }
            Nominal::DirectLinkSet(slot) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&GlobalSet(links.slots[slot]))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels));
            }
            Nominal::DirectLinkDefine(link) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&GlobalSet(links.slots[&crate::portable::hir::link_parts(*link).0]))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels));
            }
            Nominal::LiveDispatcher | Nominal::IFnLiveDispatcher => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index(if matches!(operation, Nominal::IFnLiveDispatcher) { "ifn-live-dispatcher-new" } else { "protocol-live-dispatcher-new" })));
            }
            Nominal::NativeMarker(kind) | Nominal::NativeSet(kind) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&I32Const(kind.index()));
                if let Some(argument) = arguments.get(1) {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index(
                    if matches!(operation, Nominal::NativeMarker(_)) {
                        "protocol-native-marker-set"
                    } else {
                        "protocol-native-method-set"
                    },
                )));
            }
            Nominal::ApplySpread => {
                function.instruction(&LocalGet(arguments[0].0 as u32 + offset));
                for argument in &arguments[1..arguments.len() - 1] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: arguments.len() as u32 - 2 })
                    .instruction(&LocalGet(arguments.last().unwrap().0 as u32 + offset))
                    .instruction(&Call(index("apply")));
            }
            Nominal::Array | Nominal::Descriptor(_) | Nominal::CoreDescriptor | Nominal::CoreStaticsDescriptor | Nominal::CoreClosedDescriptor | Nominal::CoreConstructibleDescriptor => {
                let mutable = match operation {
                    Nominal::Descriptor(mutable) => *mutable,
                    _ => 0,
                };
                // Descriptors take the type's name last (#304).
                let named = usize::from(*operation != Nominal::Array);
                let fields = arguments.len() - mutable - named;
                for argument in &arguments[..fields] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&ArrayNewFixed {
                    array_type_index: runtime_abi::ARGS,
                    array_size: fields as u32,
                });
                // Descriptors also take their mutable field names.
                if *operation != Nominal::Array {
                    if mutable == 0 {
                        function.instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels));
                    } else {
                        for argument in &arguments[fields..fields + mutable] {
                            function.instruction(&LocalGet(argument.0 as u32 + offset));
                        }
                        function.instruction(&ArrayNewFixed {
                            array_type_index: runtime_abi::ARGS,
                            array_size: mutable as u32,
                        });
                    }
                }
                if *operation != Nominal::Array {
                    let name = arguments.last().expect("descriptor name");
                    function.instruction(&LocalGet(name.0 as u32 + offset));
                }
                if matches!(operation, Nominal::Descriptor(_)) {
                    function.instruction(&Call(index("descriptor-new")));
                } else if *operation == Nominal::CoreDescriptor {
                    function.instruction(&Call(index("descriptor-new-core")));
                } else if *operation == Nominal::CoreStaticsDescriptor {
                    function.instruction(&Call(index("descriptor-new-core-statics")));
                } else if *operation == Nominal::CoreClosedDescriptor {
                    function.instruction(&Call(index("descriptor-new-core-closed")));
                } else if *operation == Nominal::CoreConstructibleDescriptor {
                    function.instruction(&Call(index("descriptor-new-core-constructible")));
                }
            }
            Nominal::Construct => {
                // Operands are already evaluated SSA locals. A site
                // holding this constructor builds its object inline
                // from the fresh arguments, as object-new would
                // (#443): the descriptor, the fields, a prototype
                // cell and an unassigned identity UID. Otherwise
                // the site asks construct-site-admit whether to hold
                // it, then selects the live plan at the original
                // constructor-selection point: plain descriptors
                // share runtime construction directly, and special
                // constructor closures retain generic invocation.
                let site = construct_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let constructor = arguments[0].0 as u32 + offset;
                let count = arguments.len() as u32 - 1;
                let none = HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq };
                function
                    .instruction(&LocalGet(constructor))
                    .instruction(&GlobalGet(site))
                    .instruction(&RefEq)
                    .instruction(&If(BlockType::Result(VALUE)))
                    .instruction(&GlobalGet(site + 1))
                    .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::DESCRIPTOR)));
                for argument in &arguments[1..] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function
                    .instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: count })
                    .instruction(&GlobalGet(site + 2))
                    .instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: 1 })
                    .instruction(&I32Const(0))
                    .instruction(&RefI31)
                    .instruction(&StructNew(runtime_abi::OBJECT))
                    .instruction(&Else)
                    .instruction(&LocalGet(constructor))
                    .instruction(&Call(index("constructor-descriptor")))
                    .instruction(&I32Const(count as i32))
                    .instruction(&Call(index("construct-site-admit")))
                    .instruction(&GlobalSet(site + 1))
                    .instruction(&GlobalGet(site + 1))
                    .instruction(&RefIsNull)
                    .instruction(&If(BlockType::Empty))
                    .instruction(&RefNull(none))
                    .instruction(&GlobalSet(site))
                    .instruction(&Else)
                    .instruction(&GlobalGet(site + 1))
                    .instruction(&Call(index("owned-descriptor-prototype")))
                    .instruction(&GlobalSet(site + 2))
                    .instruction(&LocalGet(constructor))
                    .instruction(&GlobalSet(site))
                    .instruction(&End)
                    .instruction(&LocalGet(constructor))
                    .instruction(&Call(index("constructor-descriptor")))
                    .instruction(&Call(index("source-constructor-plan")));
                for argument in &arguments[1..] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function
                    .instruction(&ArrayNewFixed { array_type_index: runtime_abi::ARGS, array_size: count })
                    .instruction(&Call(index("source-construct-from-plan")))
                    .instruction(&End);
            }
            Nominal::CheckNumericCallee => {
                let callee = arguments[0].0 as u32 + offset;
                // Descriptors are never closures or callable objects.
                // Reject them before arguments, without changing the
                // call site's entry-cache-only convention (ADR-0004).
                let message: Vec<_> = "Not callable".encode_utf16().collect();
                function.instruction(&LocalGet(callee))
                    .instruction(&RefTestNonNull(HeapType::Concrete(runtime_abi::DESCRIPTOR)))
                    .instruction(&If(BlockType::Empty))
                    .instruction(&GlobalGet(context.not_callable_global.expect("collected error descriptor")))
                    .instruction(&GlobalGet(literals[&message]))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&runtime_abi::sentinel_in(runtime_abi::NIL, sentinels))
                    .instruction(&I32Const(0)).instruction(&RefI31)
                    .instruction(&StructNew(runtime_abi::LANGUAGE_ERROR))
                    .instruction(&Throw(0)).instruction(&End)
                    .instruction(&LocalGet(callee));
            }
            Nominal::NumericClass(kind) => {
                function.instruction(&I32Const(i32::from(*kind))).instruction(&Call(index("numeric-class-value")));
            }
            Nominal::Instance => {
                // The site's cached test (#378). An i31 is no
                // instance, which is answered inline once the site
                // holds this constructor, as the test would answer
                // it (#444); a cold or other site takes the test.
                let cache = instance_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let (constructor, value) = (arguments[0].0 as u32 + offset, arguments[1].0 as u32 + offset);
                function
                    .instruction(&Block(BlockType::Result(ValType::I32)))
                    .instruction(&LocalGet(value))
                    .instruction(&RefTestNonNull(HeapType::I31))
                    .instruction(&If(BlockType::Empty))
                    .instruction(&GlobalGet(cache))
                    .instruction(&StructGet { struct_type_index: runtime_abi::NAMED_SITE, field_index: runtime_abi::SITE_DESCRIPTOR })
                    .instruction(&LocalGet(constructor))
                    .instruction(&RefEq)
                    .instruction(&If(BlockType::Empty))
                    .instruction(&I32Const(0))
                    .instruction(&Br(2))
                    .instruction(&End)
                    .instruction(&End);
                let site =|field| [GlobalGet(cache), StructGet { struct_type_index: runtime_abi::NAMED_SITE, field_index: field }];
                let object = || [LocalGet(object_local), StructGet { struct_type_index: 7, field_index: 0 }];
                // A source object, cast once; anything else takes the test.
                let object_type = RefType { nullable: false, heap_type: HeapType::Concrete(7) };
                let mut code = vec![Block(BlockType::Empty), Block(BlockType::Result(ValType::Ref(object_type))), LocalGet(value),
                    BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: object_type },
                    Drop, Br(1), End, LocalSet(object_local)];
                // The site's constructor at its epoch: an object of
                // its descriptor, other than its prototype, is an
                // instance (#445); one of the descriptor and
                // prototype the test found not to be an instance
                // isn't (#457). Its one-element prototype cell is
                // read in the args local.
                let storage = storage_locals + 6;
                code.extend(site(runtime_abi::SITE_DESCRIPTOR));
                code.extend([LocalGet(constructor), RefEq]);
                code.extend(site(runtime_abi::SITE_EPOCH));
                code.extend([GlobalGet(epoch_global), I32Eq, I32And, If(BlockType::Empty)]);
                code.extend(object());
                code.extend(site(runtime_abi::SITE_METHOD));
                code.extend([RefEq, If(BlockType::Empty), LocalGet(value)]);
                code.extend(site(runtime_abi::SITE_DESCRIPTOR_2));
                code.extend([RefEq, I32Eqz, If(BlockType::Empty), I32Const(1), Br(4), End, Else]);
                code.extend(object());
                code.extend(site(runtime_abi::SITE_OWNER_VALUE));
                code.push(RefEq);
                code.extend(site(runtime_abi::SITE_OWNER_EPOCH));
                code.extend([GlobalGet(epoch_global), I32Eq, I32And, If(BlockType::Empty)]);
                let args = RefType { nullable: false, heap_type: HeapType::Concrete(runtime_abi::ARGS) };
                code.extend([Block(BlockType::Empty), Block(BlockType::Result(ValType::Ref(args))),
                    LocalGet(object_local), StructGet { struct_type_index: 7, field_index: 2 },
                    BrOnCast { relative_depth: 0, from_ref_type: RefType::EQREF, to_ref_type: args },
                    Drop, Br(1), End,
                    LocalTee(storage), ArrayLen, I32Const(1), I32Ne, BrIf(0),
                    LocalGet(storage), I32Const(0), ArrayGet(runtime_abi::ARGS)]);
                code.extend(site(runtime_abi::SITE_OWNER));
                code.extend([RefEq, If(BlockType::Empty), I32Const(0), Br(6), End, End, End, End, End, End]);
                for instruction in &code {
                    function.instruction(instruction);
                }
                function
                    .instruction(&GlobalGet(cache))
                    .instruction(&LocalGet(constructor))
                    .instruction(&LocalGet(value))
                    .instruction(&Call(index("instance-site-test")))
                    .instruction(&End);
            }
            Nominal::Set | Nominal::Marker => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&Call(index("constructor-descriptor")));
                for argument in &arguments[1..] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index(
                    if *operation == Nominal::Instance {
                        "object-instance"
                    } else if *operation == Nominal::Marker {
                        "protocol-marker-set"
                    } else {
                        "protocol-method-set"
                    },
                )));
                if *operation == Nominal::Set {
                    function.instruction(&LocalGet(arguments[2].0 as u32 + offset));
                }
            }
            Nominal::VarMetadataDefine { staged, macro_flag } => {
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                if let Some(flag) = macro_flag {
                    function.instruction(&runtime_abi::sentinel_in(if *flag { runtime_abi::TRUE } else { runtime_abi::FALSE }, sentinels));
                }
                function.instruction(&I32Const(i32::from(*staged)))
                    .instruction(&Call(index("var-metadata-define")));
            }
            Nominal::FieldSet(field) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&I32Const(*field as i32))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset))
                    .instruction(&Call(index("object-field-set")))
                    .instruction(&LocalGet(arguments[1].0 as u32 + offset));
            }
            Nominal::Field(field) => {
                // Inline (#378): an object's field in range is read
                // from its fields array; anything else, with its
                // errors, takes object-field-get. One type test,
                // which casts, and one read of the fields array,
                // held in the args storage local (#445).
                let object = arguments[0].0 as u32 + offset;
                let storage = storage_locals + 6;
                let cached = fields_of.get(&(arguments[0].0 as u32)).copied();
                let slow = |function: &mut Function| {
                    function
                        .instruction(&LocalGet(object))
                        .instruction(&I32Const(*field as i32))
                        .instruction(&Call(index("object-field-get")));
                };
                if let Some(fields) = cached {
                    // The parameter's fields array, read on entry.
                    function
                        .instruction(&Block(BlockType::Result(VALUE)))
                        .instruction(&Block(BlockType::Empty))
                        .instruction(&LocalGet(fields))
                        .instruction(&BrOnNull(0))
                        .instruction(&LocalTee(storage))
                        .instruction(&ArrayLen)
                        .instruction(&I32Const(*field as i32))
                        .instruction(&I32LeU)
                        .instruction(&BrIf(0))
                        .instruction(&LocalGet(storage))
                        .instruction(&I32Const(*field as i32))
                        .instruction(&ArrayGet(runtime_abi::ARGS))
                        .instruction(&Br(1))
                        .instruction(&End);
                    slow(function);
                    function.instruction(&End);
                } else {
                function
                    .instruction(&Block(BlockType::Result(VALUE)))
                    .instruction(&Block(BlockType::Result(ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(7) }))))
                    .instruction(&LocalGet(object))
                    .instruction(&BrOnCast {
                        relative_depth: 0,
                        from_ref_type: RefType::EQREF,
                        to_ref_type: RefType { nullable: false, heap_type: HeapType::Concrete(7) },
                    })
                    .instruction(&Drop);
                slow(function);
                function
                    .instruction(&Br(1))
                    .instruction(&End)
                    .instruction(&StructGet { struct_type_index: 7, field_index: 1 })
                    .instruction(&LocalTee(storage))
                    .instruction(&ArrayLen)
                    .instruction(&I32Const(*field as i32))
                    .instruction(&I32GtU)
                    .instruction(&If(BlockType::Result(VALUE)))
                    .instruction(&LocalGet(storage))
                    .instruction(&I32Const(*field as i32))
                    .instruction(&ArrayGet(runtime_abi::ARGS))
                    .instruction(&Else);
                slow(function);
                function.instruction(&End).instruction(&End);
                }
            }
            Nominal::Key(field) => {
                function
                    .instruction(&LocalGet(arguments[0].0 as u32 + offset))
                    .instruction(&I32Const(*field as i32))
                    .instruction(&Call(index(
                        if matches!(operation, Nominal::Field(_)) {
                            "object-field-get"
                        } else {
                            "protocol-key"
                        },
                    )));
            }
            Nominal::ObjectInvoke if object_call_sites.contains_key(&(ir as *const IrFunction as usize, inst.result.0 as u32)) => {
                // A method call site (#462): the method it last saw
                // calls the entry it holds; another asks the
                // runtime for an Object wrapper's function, which
                // the site then holds with its entry. A method
                // that isn't one is held with a null function, and
                // it and any other take object-method-invoke-N.
                let first = object_call_sites[&(ir as *const IrFunction as usize, inst.result.0 as u32)];
                let (method_global, function_global, entry_global) = (first, first + 1, first + 2);
                let n = arguments.len() - 2;
                let k = n as u32 + 1;
                let method = arguments[0].0 as u32 + offset;
                let operands = |function: &mut Function, from: usize| {
                    for argument in &arguments[from..] {
                        function.instruction(&LocalGet(argument.0 as u32 + offset));
                    }
                };
                let cached_call = |function: &mut Function| {
                    function.instruction(&GlobalGet(function_global)).instruction(&GlobalGet(entry_global)).instruction(&RefAsNonNull);
                    operands(function, 1);
                    function.instruction(&Call(index(object_method_call_name(n))));
                };
                let uncached = |function: &mut Function| {
                    operands(function, 0);
                    function.instruction(&Call(index(object_method_invoke_name(n))));
                };
                function
                    .instruction(&Block(BlockType::Result(VALUE)))
                    .instruction(&Block(BlockType::Empty))
                    .instruction(&LocalGet(method))
                    .instruction(&GlobalGet(method_global))
                    .instruction(&RefEq)
                    .instruction(&I32Eqz)
                    .instruction(&BrIf(0))
                    .instruction(&GlobalGet(function_global))
                    .instruction(&RefIsNull)
                    .instruction(&If(BlockType::Result(VALUE)));
                uncached(function);
                function.instruction(&Else);
                cached_call(function);
                function.instruction(&End).instruction(&Br(1)).instruction(&End);
                operands(function, 0);
                function
                    .instruction(&Call(index(object_method_site_name(n))))
                    .instruction(&LocalSet(method_local))
                    .instruction(&LocalGet(method))
                    .instruction(&GlobalSet(method_global))
                    .instruction(&LocalGet(method_local))
                    .instruction(&GlobalSet(function_global))
                    .instruction(&LocalGet(method_local))
                    .instruction(&RefIsNull)
                    .instruction(&If(BlockType::Result(VALUE)));
                uncached(function);
                function
                    .instruction(&Else)
                    .instruction(&LocalGet(method_local))
                    .instruction(&RefCastNonNull(HeapType::Concrete(runtime_abi::CLOSURE)))
                    .instruction(&StructGet { struct_type_index: runtime_abi::CLOSURE, field_index: runtime_abi::CLOSURE_CODE })
                    .instruction(&StructGet { struct_type_index: runtime_abi::CODE, field_index: runtime_abi::CODE_ENTRY + k })
                    .instruction(&GlobalSet(entry_global));
                cached_call(function);
                function.instruction(&End).instruction(&End);
            }
            Nominal::ObjectInvoke if arguments.len() - 2 < runtime_abi::MAX_FIXED as usize => {
                // No argument array (#378): object-method-invoke-N.
                for argument in arguments {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function.instruction(&Call(index(object_method_invoke_name(arguments.len() - 2))));
            }
            Nominal::ObjectInvoke => {
                for argument in &arguments[..2] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                for argument in &arguments[2..] {
                    function.instruction(&LocalGet(argument.0 as u32 + offset));
                }
                function
                    .instruction(&ArrayNewFixed {
                        array_type_index: runtime_abi::ARGS,
                        array_size: arguments.len() as u32 - 2,
                    })
                    .instruction(&Call(index("object-method-invoke")));
            }
            Nominal::Class
            | Nominal::BindingDefined
            | Nominal::BindingGetter
            | Nominal::BindingGetterMacro
            | Nominal::BindingGetterMacroSet
            | Nominal::BindingSnapshot
            | Nominal::BindingRootSet
            | Nominal::BindingRootDefine
            | Nominal::DecimalContextNew
            | Nominal::DecimalContextGetter
            | Nominal::CoerceString
            | Nominal::ConcatString
            | Nominal::JoinStrings
            | Nominal::ValueAdd
            | Nominal::StringIndexOf
            | Nominal::StringSlice
            | Nominal::StringFromUnit
            | Nominal::LanguageError
            | Nominal::IsLanguageError
            | Nominal::IsNativeObject
            | Nominal::FixedArityFn
            | Nominal::ApplySequenceOps
            | Nominal::ListFunction
            | Nominal::ApplyCallee
            | Nominal::ApplyToSeq
            | Nominal::ApplyFixed
            | Nominal::IsTypeConstructor
            | Nominal::ValueConstructor
            | Nominal::TypeName
            | Nominal::DisplayLeaf
            | Nominal::SourceFunctionName
            | Nominal::SameNominalType
            | Nominal::NativeObjectFactory
            | Nominal::NativeObjectDefaultPrototype
            | Nominal::CurrentThis
            | Nominal::ObjectCoerceString
            | Nominal::NativeObjectGet
            | Nominal::NativeObjectSet
            | Nominal::NativeObjectStrictSet
            | Nominal::ObjectSet
            | Nominal::NamedGet
            | Nominal::CallableGet
            | Nominal::NamedSet
            | Nominal::CoreNamedGet
            | Nominal::CoreNamedSet
            | Nominal::BuiltinClassGuard
            | Nominal::BuiltinConstructGuard
            | Nominal::Protocol
            | Nominal::Dispatcher
            | Nominal::ObjectDescriptor
            | Nominal::MethodGet
            | Nominal::Satisfies
            | Nominal::NativeSatisfies => {
                let named = matches!(operation, Nominal::NamedGet | Nominal::NamedSet);
                // An unprivileged callable read (owner, name, keys,
                // caller) runs the same guards on owner and name.
                let guarded_callable = *operation == Nominal::CallableGet && arguments.len() == 4;
                if guarded_callable {
                    let [owner, name, _, caller] = [0, 1, 2, 3].map(|i| LocalGet(arguments[i].0 as u32 + offset));
                    for instruction in [owner, name.clone(), Call(index("builtin-internal-get-guard")), name, caller,
                        Call(index("user-field-get-guard"))] {
                        function.instruction(&instruction);
                    }
                }
                for (position, argument) in arguments.iter().enumerate() {
                    if guarded_callable && (position == 0 || position == 3) {
                        continue;
                    }
                    let local = LocalGet(argument.0 as u32 + offset);
                    // Unprivileged named access first rejects built-in
                    // fields, then user field mutability and type
                    // privacy: guard(owner, name[, caller]) leaves
                    // the owner. The caller operand is not passed on.
                    if named && position == 2 {
                        function.instruction(&local).instruction(&Call(index(
                            if *operation == Nominal::NamedSet { "user-field-set-guard" } else { "user-field-get-guard" })));
                        function.instruction(&LocalGet(arguments[1].0 as u32 + offset));
                        continue;
                    }
                    function.instruction(&local);
                    if named && position == 1 {
                        function
                            .instruction(&Call(index(if *operation == Nominal::NamedSet {
                                "builtin-internal-set-guard"
                            } else {
                                "builtin-internal-get-guard"
                            })))
                            .instruction(&local);
                    }
                }
                function.instruction(&Call(index(match operation {
                    Nominal::Class => "class-value-new",
                    Nominal::BindingDefined => "binding-defined",
                    Nominal::BindingGetter => "binding-getter",
                    Nominal::BindingGetterMacro => "binding-getter-macro?",
                    Nominal::BindingGetterMacroSet => "binding-getter-macro-set!",
                    Nominal::BindingSnapshot => "binding-snapshot",
                    Nominal::BindingRootSet => "binding-root-set",
                    Nominal::BindingRootDefine => "binding-root-define",
                    Nominal::DecimalContextNew => "decimal-context-new",
                    Nominal::DecimalContextGetter => "decimal-context-getter-install",
                    Nominal::CoerceString => "coerce-string",
                    Nominal::ObjectCoerceString => "object-coerce-string",
                    Nominal::ConcatString => "string-concat",
                    Nominal::JoinStrings => "string-join",
                    Nominal::ValueAdd => "value-add",
                    Nominal::StringIndexOf => "string-index-of",
                    Nominal::StringSlice => "string-slice",
                    Nominal::StringFromUnit => "string-from-unit",
                    Nominal::LanguageError => "language-error-new",
                    Nominal::IsLanguageError => "language-error-is",
                    Nominal::NativeObjectFactory => "native-object-factory-function",
                    Nominal::IsNativeObject => "native-object?",
                    Nominal::FixedArityFn => "fn-fixed-arity?",
                    Nominal::ApplySequenceOps => "apply-sequence-ops",
                    Nominal::ListFunction => "list-function",
                    Nominal::ApplyCallee => "apply-callee",
                    Nominal::ApplyToSeq => "apply-to-seq",
                    Nominal::ApplyFixed => "apply-fixed",
                    Nominal::IsTypeConstructor => "class-value-is",
                    Nominal::ValueConstructor => "value-constructor",
                    Nominal::TypeName => "class-value-name",
                    Nominal::DisplayLeaf => "value-display-text",
                    Nominal::SourceFunctionName => "closure-source-name",
                    Nominal::SameNominalType => "object-same-descriptor",
                    Nominal::NativeObjectDefaultPrototype => "native-object-default-prototype",
                    Nominal::CurrentThis => "current-this",
                    Nominal::NativeObjectGet => "native-object-property-get",
                    Nominal::NativeObjectSet => "native-object-property-set",
                    Nominal::NativeObjectStrictSet => "native-object-property-set-strict",
                    Nominal::ObjectSet => "object-method-set",
                    Nominal::NamedGet | Nominal::CoreNamedGet => "named-property-get",
                    Nominal::BuiltinClassGuard => "builtin-extension-guard",
                    Nominal::BuiltinConstructGuard => "builtin-construct-guard",
                Nominal::CallableGet => "callable-property-get",
                    Nominal::NamedSet | Nominal::CoreNamedSet => "named-property-set",
                    Nominal::Protocol => "protocol-value-new",
                    Nominal::Dispatcher => "protocol-dispatcher-new",
                    Nominal::ObjectDescriptor => "object-descriptor",
                    Nominal::MethodGet => "protocol-class-method-get",
                    Nominal::NativeSatisfies => "protocol-native-satisfies",
                    _ => "protocol-marker-satisfies",
                })));
            }
        }
        if matches!(operation, Nominal::VarMetadataDefine { .. })
            && metadata_result_used.as_ref().is_some_and(|used| !used[inst.result.0])
        {
            function.instruction(&Drop);
        } else if matches!(locals.of(inst.result), unboxed::Repr::Flag | unboxed::Repr::Long | unboxed::Repr::Double) {
            // Its i32 truth value (#387), or a parameter cast's
            // raw long or double (#385); uses that need a value
            // take it boxed.
            function.instruction(&LocalSet(locals.raw(inst.result)));
        } else {
            if operation.result() == Type::Bool {
                for instruction in runtime_abi::boolean_in(sentinels) {
                    function.instruction(&instruction);
                }
            }
            function.instruction(&LocalSet(inst.result.0 as u32 + offset));
        }
    }
}
