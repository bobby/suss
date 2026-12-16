//! Named field lookup and descriptor-, epoch-, and owner-guarded caches.
use super::*;

pub(crate) const SITE_DESCRIPTOR: u32 = 0;
pub(crate) const SITE_SLOT: u32 = 1;
pub(crate) const SITE_METHOD: u32 = 2;
pub(crate) const SITE_EPOCH: u32 = 3;
pub(crate) const SITE_DESCRIPTOR_2: u32 = 4;
pub(crate) const SITE_EPOCH_2: u32 = 5;
pub(crate) const SITE_METHOD_2: u32 = 6;
pub(crate) const SITE_OWNER: u32 = 7;
pub(crate) const SITE_OWNER_EPOCH: u32 = 8;
pub(crate) const SITE_OWNER_VALUE: u32 = 9;
/// A new site's fields: no descriptor or owner (none is null) and no epoch.
pub fn named_site_initializer() -> Vec<Instruction<'static>> {
    use Instruction::*;
    let null = || RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq });
    vec![
        null(), I32Const(-1), null(), I32Const(-1),
        null(), I32Const(-1), null(),
        null(), I32Const(-1), null(),
        StructNew(NAMED_SITE),
    ]
}
/// `named-site-get(site, object, name)` (#378): a core named read through its
/// site's cache. An object with the site's descriptor reads the cached field,
/// or the cached method while the protocol epoch is unchanged; the second
/// method entry serves a site that alternates between two types; a function
/// owner reads its cached named property. Otherwise the field slot, the
/// descriptor's own method or the function's own property is looked up and
/// cached, and anything else takes `named-property-get`, uncached.
pub(super) fn named_site_get(b: &mut Builder) {
    use Instruction::*;
    // Params: 0 site, 1 object, 2 name. Locals: 3 descriptor, 4 slot, 5 value,
    // 6 the object as a user object, cast once (#389).
    let site = |field| [LocalGet(0), StructGet { struct_type_index: NAMED_SITE, field_index: field }];
    let set = |field: u32, value: Vec<Instruction<'static>>| {
        let mut code = vec![LocalGet(0)];
        code.extend(value);
        code.push(StructSet { struct_type_index: NAMED_SITE, field_index: field });
        code
    };
    let epoch = || vec![GlobalGet(PROTOCOL_EPOCH_GLOBAL)];
    let property_get = b.names["named-property-get"];
    let full = || [LocalGet(1), LocalGet(2), Call(property_get), Return];
    let field_read = |slot: u32| [
        LocalGet(1), LocalGet(slot), Call(b.names["object-field-get"]), Return,
    ];
    // The descriptor's own method, cached in the first entry (its method
    // moves to the second), or the full lookup when it has none.
    let mut method = vec![
        LocalGet(3), LocalGet(2), Call(b.names["descriptor-method-get"]), LocalTee(5),
        RefIsNull, LocalGet(5), sentinel_value(NIL), RefEq, I32Or, If(BlockType::Empty),
    ];
    method.extend(full());
    method.push(End);
    method.extend(site(SITE_SLOT));
    method.extend([I32Const(0), I32LtS, If(BlockType::Empty)]);
    method.extend(set(SITE_DESCRIPTOR_2, site(SITE_DESCRIPTOR).to_vec()));
    method.extend(set(SITE_EPOCH_2, site(SITE_EPOCH).to_vec()));
    method.extend(set(SITE_METHOD_2, site(SITE_METHOD).to_vec()));
    method.push(End);
    method.extend(set(SITE_DESCRIPTOR, vec![LocalGet(3)]));
    method.extend(set(SITE_SLOT, vec![I32Const(-1)]));
    method.extend(set(SITE_METHOD, vec![LocalGet(5)]));
    method.extend(set(SITE_EPOCH, epoch()));
    method.extend([LocalGet(5), Return]);

    let mut code = vec![LocalGet(1), RefTestNonNull(HeapType::Concrete(7)), If(BlockType::Empty)];
    code.extend([LocalGet(1), RefCastNonNull(HeapType::Concrete(7)), LocalTee(6), StructGet { struct_type_index: 7, field_index: 0 }, LocalTee(3)]);
    code.extend(site(SITE_DESCRIPTOR));
    code.extend([RefEq, If(BlockType::Empty)]);
    code.extend(site(SITE_SLOT));
    code.extend([LocalTee(4), I32Const(0), I32GeS, If(BlockType::Empty)]);
    code.extend(field_read(4));
    code.push(End);
    code.extend(site(SITE_EPOCH));
    code.extend(epoch());
    code.extend([I32Eq, If(BlockType::Empty)]);
    code.extend(site(SITE_METHOD));
    code.extend([Return, End]);
    code.extend(method.clone());
    code.push(End);
    code.push(LocalGet(3));
    code.extend(site(SITE_DESCRIPTOR_2));
    code.push(RefEq);
    code.extend(site(SITE_EPOCH_2));
    code.extend(epoch());
    code.extend([I32Eq, I32And, If(BlockType::Empty)]);
    code.extend(site(SITE_METHOD_2));
    code.extend([Return, End]);
    code.extend([LocalGet(1), LocalGet(2), Call(b.names["named-field-slot"]), LocalTee(4), I32Const(0), I32GeS, If(BlockType::Empty)]);
    code.extend(set(SITE_DESCRIPTOR, vec![LocalGet(3)]));
    code.extend(set(SITE_SLOT, vec![LocalGet(4)]));
    code.extend(field_read(4));
    code.push(End);
    code.extend(method);
    code.push(End);
    // A function's own named property, such as a constructor static.
    code.extend([LocalGet(1), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty)]);
    code.push(LocalGet(1));
    code.extend(site(SITE_OWNER));
    code.push(RefEq);
    code.extend(site(SITE_OWNER_EPOCH));
    code.extend(epoch());
    code.extend([I32Eq, I32And, If(BlockType::Empty)]);
    code.extend(site(SITE_OWNER_VALUE));
    code.extend([Return, End]);
    code.extend([LocalGet(1), LocalGet(2), Call(b.names["closure-named-get"]), LocalTee(5), RefIsNull, If(BlockType::Empty)]);
    code.extend(full());
    code.push(End);
    code.extend(set(SITE_OWNER, vec![LocalGet(1)]));
    code.extend(set(SITE_OWNER_EPOCH, epoch()));
    code.extend(set(SITE_OWNER_VALUE, vec![LocalGet(5)]));
    code.extend([LocalGet(5), Return, End]);
    code.extend(full());
    b.function_with_locals("named-site-get", &[reference(NAMED_SITE), VALUE, VALUE], &[VALUE], &[(1, VALUE), (1, ValType::I32), (1, VALUE), (1, ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(7) }))], &code);
}

/// `user-named-site-get(site, owner, name, caller)` (#462): a user named
/// read, `(.-field obj)` or a method call's lookup, through its site's cache.
/// The built-in-internals and field-privacy guards answer by the owner's
/// descriptor, the name and the caller alone, so a source object of a
/// descriptor the site holds, for the caller the site was filled for, reads
/// the cached field or method as `named-site-get` does, without them.
/// Anything else runs both guards, then, for a source object, `named-site-get`,
/// which fills the cache; any other owner takes `named-property-get`. The
/// owner-value field holds the caller; another caller clears the descriptors.
pub(super) fn user_named_site_get(b: &mut Builder) {
    use Instruction::*;
    // Params: 0 site, 1 owner, 2 name, 3 caller. Locals: 4 descriptor, 5 slot.
    let site = |field| [LocalGet(0), StructGet { struct_type_index: NAMED_SITE, field_index: field }];
    let set = |field: u32, value: Vec<Instruction<'static>>| {
        let mut code = vec![LocalGet(0)];
        code.extend(value);
        code.push(StructSet { struct_type_index: NAMED_SITE, field_index: field });
        code
    };
    let null = || RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq });
    let epoch = || [GlobalGet(PROTOCOL_EPOCH_GLOBAL)];
    let mut code = vec![LocalGet(1), RefTestNonNull(HeapType::Concrete(OBJECT)), LocalGet(3)];
    code.extend(site(SITE_OWNER_VALUE));
    code.extend([RefEq, I32And, If(BlockType::Empty)]);
    code.extend([LocalGet(1), RefCastNonNull(HeapType::Concrete(OBJECT)), StructGet { struct_type_index: OBJECT, field_index: 0 }, LocalTee(4)]);
    code.extend(site(SITE_DESCRIPTOR));
    code.extend([RefEq, If(BlockType::Empty)]);
    code.extend(site(SITE_SLOT));
    code.extend([LocalTee(5), I32Const(0), I32GeS, If(BlockType::Empty)]);
    code.extend([LocalGet(1), LocalGet(5), Call(b.names["object-field-get"]), Return, End]);
    code.extend(site(SITE_EPOCH));
    code.extend(epoch());
    code.extend([I32Eq, If(BlockType::Empty)]);
    code.extend(site(SITE_METHOD));
    code.extend([Return, End, End, LocalGet(4)]);
    code.extend(site(SITE_DESCRIPTOR_2));
    code.push(RefEq);
    code.extend(site(SITE_EPOCH_2));
    code.extend(epoch());
    code.extend([I32Eq, I32And, If(BlockType::Empty)]);
    code.extend(site(SITE_METHOD_2));
    code.extend([Return, End, End]);
    code.extend([
        LocalGet(1), LocalGet(2), Call(b.names["builtin-internal-get-guard"]),
        LocalGet(2), LocalGet(3), Call(b.names["user-field-get-guard"]), Drop,
        LocalGet(1), RefTestNonNull(HeapType::Concrete(OBJECT)), If(BlockType::Empty),
        LocalGet(3),
    ]);
    code.extend(site(SITE_OWNER_VALUE));
    code.extend([RefEq, I32Eqz, If(BlockType::Empty)]);
    code.extend(set(SITE_DESCRIPTOR, vec![null()]));
    code.extend(set(SITE_DESCRIPTOR_2, vec![null()]));
    code.extend(set(SITE_OWNER_VALUE, vec![LocalGet(3)]));
    code.extend([End, LocalGet(0), LocalGet(1), LocalGet(2), Call(b.names["named-site-get"]), Return, End]);
    code.extend([LocalGet(1), LocalGet(2), Call(b.names["named-property-get"])]);
    b.function_with_locals(
        "user-named-site-get",
        &[reference(NAMED_SITE), VALUE, VALUE, VALUE],
        &[VALUE],
        &[(1, VALUE), (1, ValType::I32)],
        &code,
    );
}

/// `named-site-set(site, object, name, value)` (#446): a core named write,
/// `(set! (.-field object) value)`, through its site's cache. An object with
/// the site's descriptor writes the cached field and returns the value.
/// Anything else takes `named-property-set`, which checks and writes; after
/// it, a source object that isn't native caches its descriptor and the
/// field's slot, which another object of that descriptor writes the same way.
pub(super) fn named_site_set(b: &mut Builder) {
    use Instruction::*;
    // Params: 0 site, 1 object, 2 name, 3 value. Locals: 4 the slot, 5
    // named-property-set's result.
    let site = |field| [LocalGet(0), StructGet { struct_type_index: NAMED_SITE, field_index: field }];
    let set = |field: u32, value: Vec<Instruction<'static>>| {
        let mut code = vec![LocalGet(0)];
        code.extend(value);
        code.push(StructSet { struct_type_index: NAMED_SITE, field_index: field });
        code
    };
    let descriptor = || [LocalGet(1), RefCastNonNull(HeapType::Concrete(OBJECT)), StructGet { struct_type_index: OBJECT, field_index: 0 }];
    let mut code = vec![LocalGet(1), RefTestNonNull(HeapType::Concrete(OBJECT)), If(BlockType::Empty)];
    code.extend(descriptor());
    code.extend(site(SITE_DESCRIPTOR));
    code.extend([RefEq, If(BlockType::Empty)]);
    code.extend(site(SITE_SLOT));
    code.extend([LocalTee(4), I32Const(0), I32GeS, If(BlockType::Empty)]);
    code.extend([
        LocalGet(1), LocalGet(4), LocalGet(3), Call(b.names["object-field-set"]),
        LocalGet(3),
        Return,
        End,
        End,
        End,
    ]);
    code.extend([LocalGet(1), LocalGet(2), LocalGet(3), Call(b.names["named-property-set"]), LocalSet(5)]);
    code.extend([LocalGet(1), RefTestNonNull(HeapType::Concrete(OBJECT)), If(BlockType::Empty)]);
    code.extend([LocalGet(1), LocalGet(2), Call(b.names["named-field-slot"]), LocalTee(4), I32Const(0), I32GeS, If(BlockType::Empty)]);
    code.extend(set(SITE_DESCRIPTOR, descriptor().to_vec()));
    code.extend(set(SITE_SLOT, vec![LocalGet(4)]));
    code.extend([End, End, LocalGet(5)]);
    b.function_with_locals(
        "named-site-set",
        &[reference(NAMED_SITE), VALUE, VALUE, VALUE],
        &[VALUE],
        &[(1, ValType::I32), (1, VALUE)],
        &code,
    );
}


pub(super) fn field_slot(b: &mut Builder) {
    use Instruction::*;
    // `named-field-slot(object, name)`: the index of a nominal object's field
    // with this name in its descriptor's schema, or -1 (#361). Call sites
    // cache it per descriptor, as a schema never changes.
    let mut body = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(7)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(-1),
        Return,
        End,
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(7)),
        StructGet { struct_type_index: 7, field_index: 0 },
        StructGet { struct_type_index: DESCRIPTOR, field_index: 1 },
        LocalTee(2),
        RefTestNonNull(HeapType::Concrete(ARGS)),
        I32Eqz,
        If(BlockType::Empty),
        I32Const(-1),
        Return,
        End,
        // From the last field: names that munge alike share the last
        // declaration's slot, as property-find answers (#462).
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        ArrayLen,
        LocalSet(3),
        Block(BlockType::Empty),
        Loop(BlockType::Empty),
        LocalGet(3),
        I32Eqz,
        BrIf(1),
        LocalGet(3),
        I32Const(1),
        I32Sub,
        LocalSet(3),
        LocalGet(2),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        LocalGet(3),
        ArrayGet(ARGS),
        LocalGet(1),
        Call(b.names["property-key-equal"]),
        If(BlockType::Empty),
        LocalGet(3),
        Return,
        End,
        Br(0),
        End,
        End,
        I32Const(-1),
    ];
    b.function_with_locals("named-field-slot", &[VALUE, VALUE], &[ValType::I32], &[(1, VALUE), (1, ValType::I32)], &body);
}
