//! Access checks for built-in and declared fields and constructors.
use super::*;
use Instruction::*;

pub(super) fn guards(b: &mut Builder, equal: u32, find: u32) {
    // Static members of user-facing collections that user code may read.
    const PUBLIC_STATICS: &[&str] = &[
        "EMPTY", "fromArray", "fromArrays", "createWithCheck", "createAsIfByAssoc", "HASHMAP_THRESHOLD",
    ];
    // Unprivileged named access (owner, name) -> owner (design decision
    // 2026-10-25). Fields of built-in instances are private to suss.core while
    // their methods stay public, as in Clojure. Only user-facing collection
    // classes expose whitelisted static reads; node classes, prototypes and
    // other statics stay private, and no built-in class accepts writes.
    for writing in [false, true] {
        let mut body = vec![LocalGet(0), RefTestNonNull(HeapType::Concrete(7)), If(BlockType::Empty)];
        structure(&mut body, 0, 7, 0);
        body.push(LocalSet(2));
        flag(&mut body, 2, nominal::CORE_PRIVATE_BIT);
        if writing {
            runtime_built(&mut body, 2);
            body.push(I32Or);
        }
        body.extend([If(BlockType::Empty)]);
        body.extend([LocalGet(2), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)), StructGet { struct_type_index: DESCRIPTOR, field_index: 1 }]);
        find_field(&mut body, find);
        body.extend([I32Const(0), I32GeS, If(BlockType::Empty)]);
        throw_error(&mut body, "Built-in type internals are private to suss.core");
        body.extend([End, End, End]);
        body.extend([LocalGet(0), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty),
            LocalGet(0), Call(b.names["closure-environment"]), LocalSet(2)]);
        flag(&mut body, 2, nominal::CORE_PRIVATE_BIT);
        if !writing {
            // Allowed only for whitelisted statics of user-facing collections.
            flag(&mut body, 2, nominal::CORE_PUBLIC_STATICS_BIT);
            body.push(I32Const(0));
            for public in PUBLIC_STATICS {
                body.push(LocalGet(1));
                name(&mut body, public);
                body.extend([Call(equal), I32Or]);
            }
            body.extend([I32And, I32Eqz, I32And]);
        }
        body.extend([If(BlockType::Empty)]);
        throw_error(&mut body, "Built-in type internals are private to suss.core");
        body.extend([End, End, LocalGet(0)]);
        b.function_with_locals(
            if writing { "builtin-internal-set-guard" } else { "builtin-internal-get-guard" },
            &[VALUE, VALUE], &[VALUE], &[(1, VALUE)], &body,
        );
    }
    // Unprivileged named access (owner, name, caller class or nil) -> owner, as
    // in Clojure (#278): fields are public and final unless declared mutable,
    // and mutable fields are private to their type. The caller is the class
    // value of the type whose inline method body contains the access.
    for writing in [false, true] {
        let mut body = vec![LocalGet(0), RefTestNonNull(HeapType::Concrete(7)), If(BlockType::Empty)];
        structure(&mut body, 0, 7, 0);
        body.push(LocalSet(3));
        body.extend([LocalGet(3), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
            StructGet { struct_type_index: DESCRIPTOR, field_index: 5 }, LocalSet(4),
            LocalGet(4), RefTestNonNull(HeapType::Concrete(ARGS)), If(BlockType::Empty),
            LocalGet(4)]);
        find_field(&mut body, find);
        body.extend([I32Const(0), I32GeS, If(BlockType::Empty), LocalGet(2), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Result(ValType::I32)),
            LocalGet(2), Call(b.names["closure-environment"]), LocalGet(3), RefEq,
            Else, I32Const(0), End, I32Eqz, If(BlockType::Empty)]);
        throw_error(&mut body, "Mutable fields are private to their type");
        body.extend([End, LocalGet(0), Return, End, End]);
        if writing {
            body.extend([LocalGet(3), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
                StructGet { struct_type_index: DESCRIPTOR, field_index: 1 }]);
            find_field(&mut body, find);
            body.extend([I32Const(0), I32GeS, If(BlockType::Empty)]);
            throw_error(&mut body, "Cannot assign an immutable field");
            body.push(End);
        }
        body.extend([End, LocalGet(0)]);
        b.function_with_locals(
            if writing { "user-field-set-guard" } else { "user-field-get-guard" },
            &[VALUE, VALUE, VALUE], &[VALUE], &[(2, VALUE)], &body,
        );
    }
    // Class value -> class value; built-in classes (including portable numeric,
    // String, Boolean, and Class descriptors) reject user extension of core
    // protocols and Object methods.
    let mut body = vec![
        LocalGet(0), Call(b.names["numeric-class-index"]), I32Const(0), I32GeS,
        If(BlockType::Empty),
    ];
    throw_error(&mut body, "Core protocols of built-in types cannot be extended outside suss.core");
    body.extend([End, LocalGet(0), RefTestNonNull(HeapType::Concrete(CLOSURE)), If(BlockType::Empty),
        LocalGet(0), Call(b.names["closure-environment"]), LocalSet(1)]);
    flag(&mut body, 1, nominal::CORE_CLOSED_BIT);
    runtime_built(&mut body, 1);
    body.push(I32Or);
    body.extend([If(BlockType::Empty)]);
    throw_error(&mut body, "Core protocols of built-in types cannot be extended outside suss.core");
    body.extend([End, End, LocalGet(0)]);
    b.function_with_locals("builtin-extension-guard", &[VALUE], &[VALUE], &[(1, VALUE)], &body);
}

fn flag(body: &mut Vec<Instruction<'static>>, descriptor: u32, bit: i64) {
    body.extend([LocalGet(descriptor), RefTestNonNull(HeapType::Concrete(DESCRIPTOR)), If(BlockType::Result(ValType::I32)),
        LocalGet(descriptor), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 0 },
        I64Const(bit), I64And, I64Const(0), I64Ne,
        Else, I32Const(0), End]);
}
// Instances of runtime-built descriptors have identities
// below the first counted one; their fields are public reads but never
// writable, like Clojure's public final exception fields. Their classes
// keep the host's read-only property semantics.
fn runtime_built(body: &mut Vec<Instruction<'static>>, descriptor: u32) {
    body.extend([LocalGet(descriptor), RefTestNonNull(HeapType::Concrete(DESCRIPTOR)), If(BlockType::Result(ValType::I32)),
        LocalGet(descriptor), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 0 },
        I64Const(nominal::CORE_CLOSED_BIT - 1), I64And, I64Const(nominal::FIRST_COUNTED_IDENTITY), I64LtS,
        Else, I32Const(0), End]);
}

pub(in crate::runtime_abi) fn constructor_guard(b: &mut Builder) {
    // Instance -> instance after unprivileged `new` (#279). Core types with
    // private internals cannot be constructed outside suss.core unless their
    // constructor is public (MapEntry, LazySeq, ...); no core type can start
    // with a forged hash cache.
    let identity = |code: &mut Vec<Instruction<'static>>, bit: i64| {
        code.extend([
            LocalGet(1),
            RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
            StructGet { struct_type_index: DESCRIPTOR, field_index: 0 },
            I64Const(bit),
            I64And,
            I64Const(0),
            I64Ne,
        ]);
    };
    let mut code = vec![
        LocalGet(0),
        RefTestNonNull(HeapType::Concrete(7)),
        If(BlockType::Empty),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(7)),
        StructGet { struct_type_index: 7, field_index: 0 },
        LocalSet(1),
        LocalGet(1),
        RefTestNonNull(HeapType::Concrete(DESCRIPTOR)),
        If(BlockType::Empty),
    ];
    identity(&mut code, nominal::CORE_PRIVATE_BIT);
    identity(&mut code, nominal::CORE_CONSTRUCTIBLE_BIT);
    code.extend([I32Eqz, I32And, If(BlockType::Empty)]);
    throw_error(&mut code, "Built-in type internals are private to suss.core");
    code.push(End);
    identity(&mut code, nominal::CORE_CLOSED_BIT);
    code.extend([If(BlockType::Empty), LocalGet(0)]);
    let units: Vec<_> = "__hash".encode_utf16().collect();
    code.extend(units.iter().map(|unit| I32Const(*unit as i32)));
    code.extend([
        ArrayNewFixed { array_type_index: STRING, array_size: units.len() as u32 },
        Call(b.names["named-property-get"]),
        LocalSet(1),
    ]);
    code.extend([LocalGet(1), sentinel_value(NIL), RefEq, I32Eqz, If(BlockType::Empty)]);
    throw_error(&mut code, "Built-in hash caches are private to suss.core");
    code.extend([End, End, End, End, LocalGet(0)]);
    b.function_with_locals("builtin-construct-guard", &[VALUE], &[VALUE], &[(1, VALUE)], &code);
}
