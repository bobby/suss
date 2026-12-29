//! Exception values store their message and direct cause in the error payload.
use super::*;
use Instruction::*;
const EXCEPTION_DESCRIPTOR: u32 = MAP_ENTRY_DESCRIPTOR_GLOBAL + 10;

pub(super) fn canonical_test_function(b: &mut Builder) {
    let value = 0;
    let mut code = vec![];
    code.extend([
        LocalGet(value),
        RefTestNonNull(HeapType::Concrete(8)),
        If(BlockType::Result(ValType::I32)),
        I32Const(0),
    ]);
    for descriptor in (0..numeric::ERROR_GLOBALS).chain([
        nominal::ERROR_GLOBAL,
        range_errors::DESCRIPTOR_GLOBAL,
    ]) {
        code.extend([
            LocalGet(value),
            RefCastNonNull(HeapType::Concrete(8)),
            StructGet {
                struct_type_index: 8,
                field_index: 0,
            },
            GlobalGet(descriptor),
            RefEq,
            I32Or,
        ]);
    }
    code.extend([Else, I32Const(0), End]);
    b.function(
        "language-error-canonical?",
        &[VALUE],
        &[ValType::I32],
        &code,
    );
}

pub(super) fn family_test(b: &Builder, code: &mut Vec<Instruction<'static>>, value: u32) {
    code.extend([
        LocalGet(value), Call(b.names["language-error-canonical?"]),
        LocalGet(value), RefTestNonNull(HeapType::Concrete(OBJECT)),
        If(BlockType::Result(ValType::I32)),
        LocalGet(value), RefCastNonNull(HeapType::Concrete(OBJECT)),
        StructGet { struct_type_index: OBJECT, field_index: 0 },
        GlobalGet(EXCEPTION_DESCRIPTOR), RefEq,
        Else, I32Const(0), End, I32Or,
    ]);
}

fn text(code: &mut Vec<Instruction<'static>>, value: &str) {
    code.extend(value.encode_utf16().map(|unit| I32Const(i32::from(unit))));
    code.push(ArrayNewFixed {
        array_type_index: STRING,
        array_size: value.encode_utf16().count() as u32,
    });
}

pub(super) fn callback(b: &mut Builder) -> u32 {
    // The kernel requires string storage. Field 2 distinguishes a missing
    // message from an empty string, and field 3 holds the cause directly.
    let mut code = vec![
        LocalGet(1), ArrayLen, I32Const(2), I32GtU, If(BlockType::Empty),
    ];
    nominal::error(&mut code);
    code.extend([
        End,
        sentinel_value(NIL), LocalSet(2),
        sentinel_value(NIL), LocalSet(3),
        LocalGet(1), ArrayLen, If(BlockType::Empty),
        LocalGet(1), I32Const(0), ArrayGet(ARGS), LocalSet(2),
        End,
        LocalGet(1), ArrayLen, I32Const(2), I32Eq, If(BlockType::Empty),
        LocalGet(1), I32Const(1), ArrayGet(ARGS), LocalSet(3),
        LocalGet(3), sentinel_value(NIL), RefEq, I32Eqz,
        If(BlockType::Empty),
        LocalGet(3), Call(b.names["language-error-is"]), I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut code);
    code.extend([
        End, End, End,
        LocalGet(0), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        LocalGet(2), sentinel_value(NIL), RefEq,
        If(BlockType::Result(VALUE)),
        ArrayNewFixed { array_type_index: STRING, array_size: 0 },
        Else,
        LocalGet(2), RefTestNonNull(HeapType::Concrete(STRING)), I32Eqz,
        If(BlockType::Empty),
    ]);
    nominal::error(&mut code);
    code.extend([
        End, LocalGet(2), End,
        RefCastNonNull(HeapType::Concrete(STRING)),
        LocalGet(2), sentinel_value(NIL), RefEq,
        If(BlockType::Result(VALUE)), sentinel_value(TRUE), Else, sentinel_value(NIL), End,
        LocalGet(3),
        I32Const(0), RefI31,
        StructNew(8),
    ]);
    let index = b.count;
    b.functions.function(INVOKE);
    let mut function = Function::new([(2, VALUE)]);
    for instruction in code {
        function.instruction(&instruction);
    }
    function.instruction(&End);
    b.code.function(&function);
    b.count += 1;
    index
}

pub(super) fn functions(b: &mut Builder, callback: u32) {
    // Descriptor-owned cache roots exactly the canonical constructor, with no
    // instance registry. RangeError retains its existing canonical root.
    for (descriptor, export, name) in [
        (nominal::ERROR_GLOBAL, "error-constructor", "Exception"),
    ] {
        let mut code = vec![
            GlobalGet(descriptor),
            GlobalGet(type_values::KEY_GLOBAL),
            Call(b.names["protocol-method-get"]),
            LocalSet(0),
            LocalGet(0),
            RefTestNonNull(HeapType::Concrete(CLOSURE)),
            If(BlockType::Empty),
            LocalGet(0),
            Return,
            End,
            GlobalGet(descriptor),
            RefFunc(callback),
            I32Const(0),
            I32Const(-1),
            Call(b.names["closure-new"]),
            LocalSet(0),
            GlobalGet(descriptor),
            GlobalGet(type_values::KEY_GLOBAL),
            LocalGet(0),
            Call(b.names["protocol-method-set"]),
            LocalGet(0),
        ];
        text(&mut code, name);
        code.extend([Call(b.names["closure-source-name-initialize"]), LocalGet(0)]);
        b.function_with_locals(export, &[], &[VALUE], &[(1, VALUE)], &code);
    }
    // Arity, unbound and not-callable errors, and invalid arguments, keep their
    // own descriptors but are Exceptions too.
    let mut code = vec![];
    for descriptor in 0..4 {
        code.extend([LocalGet(0), GlobalGet(descriptor), RefEq, If(BlockType::Empty), Call(b.names["error-constructor"]), Return, End]);
    }
    let mut plan = code.clone();
    for (descriptor, factory) in [
        (nominal::ERROR_GLOBAL, "error-constructor"),
        (range_errors::DESCRIPTOR_GLOBAL, "range-error-constructor"),
    ] {
        let branch = [
            LocalGet(0),
            GlobalGet(descriptor),
            RefEq,
            If(BlockType::Empty),
            Call(b.names[factory]),
            Return,
            End,
        ];
        code.extend(branch.iter().cloned());
        plan.extend(branch);
    }
    code.extend([LocalGet(0), Call(b.names["nominal-source-constructor-new"])]);
    b.function("source-constructor-new", &[VALUE], &[VALUE], &code);
    plan.extend([LocalGet(0), Call(b.names["nominal-source-constructor-plan"])]);
    b.function("source-constructor-plan", &[VALUE], &[VALUE], &plan);
    b.function(
        "source-construct-from-plan", &[VALUE, reference(ARGS)], &[VALUE],
        &[
            LocalGet(0), RefTestNonNull(HeapType::Concrete(DESCRIPTOR)),
            If(BlockType::Result(VALUE)),
            LocalGet(0), LocalGet(1), Call(b.names["nominal-source-object-new"]),
            Else,
            LocalGet(0), LocalGet(1), Call(b.names["invoke"]),
            End,
        ],
    );
    // Construction sites cache a type they can build directly (#443): one
    // whose plan is its own descriptor, whose schema has the site's argument
    // count and whose field names are distinct. Its object is then the
    // site's fresh arguments as fields, with nothing to pad, truncate or
    // merge. A schema never changes, so the answer holds for the descriptor.
    // Params: 0 the descriptor, 1 the count. Locals: 2 the schema, 3 and 4
    // indexes, 5 the length, 6 and 7 names, 8 a unit index, 9 a name length.
    let mut code = vec![
        LocalGet(0), RefTestNonNull(HeapType::Concrete(DESCRIPTOR)), I32Eqz,
        If(BlockType::Empty), RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), Return, End,
        LocalGet(0), Call(b.names["source-constructor-plan"]), LocalGet(0), RefEq, I32Eqz,
        If(BlockType::Empty), RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), Return, End,
        LocalGet(0), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 1 },
        LocalTee(2), RefCastNonNull(HeapType::Concrete(ARGS)), ArrayLen, LocalTee(5), LocalGet(1), I32Ne,
        If(BlockType::Empty), RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), Return, End,
        I32Const(0), LocalSet(3),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(3), LocalGet(5), I32GeU, BrIf(1),
        LocalGet(2), RefCastNonNull(HeapType::Concrete(ARGS)), LocalGet(3), ArrayGet(ARGS), LocalTee(6),
        RefTestNonNull(HeapType::Concrete(STRING)), If(BlockType::Empty),
        LocalGet(3), I32Const(1), I32Add, LocalSet(4),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        LocalGet(4), LocalGet(5), I32GeU, BrIf(1),
        LocalGet(2), RefCastNonNull(HeapType::Concrete(ARGS)), LocalGet(4), ArrayGet(ARGS), LocalTee(7),
        RefTestNonNull(HeapType::Concrete(STRING)), If(BlockType::Empty),
        LocalGet(6), RefCastNonNull(HeapType::Concrete(STRING)), ArrayLen, LocalTee(9),
        LocalGet(7), RefCastNonNull(HeapType::Concrete(STRING)), ArrayLen, I32Eq,
        If(BlockType::Empty),
        I32Const(0), LocalSet(8),
        Block(BlockType::Empty), Loop(BlockType::Empty),
        // Equal names: this type takes the general path.
        LocalGet(8), LocalGet(9), I32GeU,
        If(BlockType::Empty), RefNull(HeapType::Abstract { shared: false, ty: AbstractHeapType::Eq }), Return, End,
        LocalGet(6), RefCastNonNull(HeapType::Concrete(STRING)), LocalGet(8), ArrayGetU(STRING),
        LocalGet(7), RefCastNonNull(HeapType::Concrete(STRING)), LocalGet(8), ArrayGetU(STRING),
        I32Ne, BrIf(1),
        LocalGet(8), I32Const(1), I32Add, LocalSet(8), Br(0),
        End, End,
        End,
        End,
        LocalGet(4), I32Const(1), I32Add, LocalSet(4), Br(0),
        End, End,
        End,
        LocalGet(3), I32Const(1), I32Add, LocalSet(3), Br(0),
        End, End,
        LocalGet(0),
    ];
    b.function_with_locals(
        "construct-site-admit", &[VALUE, ValType::I32], &[VALUE],
        &[(1, VALUE), (3, ValType::I32), (2, VALUE), (2, ValType::I32)], &code,
    );
    // A literal vector may stay virtual only when its captured constructor is
    // the registered core vector type and construction needs no field padding
    // or duplicate-name normalization. A miss retains ordinary construction.
    for (name, descriptor, fields) in [
        ("scalar-vector-guard", VECTOR_DESCRIPTOR_GLOBAL, 6),
        ("scalar-map-entry-guard", MAP_ENTRY_DESCRIPTOR_GLOBAL, 3),
    ] {
    let code = vec![Block(BlockType::Empty),
        LocalGet(0), RefTestNonNull(HeapType::Concrete(UNIVERSAL)), I32Eqz, BrIf(0),
        LocalGet(0), Call(b.names["closure-environment"]), LocalTee(2),
        RefTestNonNull(HeapType::Concrete(DESCRIPTOR)), I32Eqz, BrIf(0),
        LocalGet(2), GlobalGet(descriptor), RefEq, I32Eqz, BrIf(0),
        // Schema and constructor plans are immutable. A site's last admitted
        // constructor skips that scan; canonical registration is still checked
        // above on EVERY call, including after core reload or var rebinding.
        LocalGet(0), LocalGet(1), RefEq,
        If(BlockType::Empty), I32Const(1), Return, End,
        LocalGet(2), RefCastNonNull(HeapType::Concrete(DESCRIPTOR)),
        StructGet { struct_type_index: DESCRIPTOR, field_index: 1 },
        RefTestNonNull(HeapType::Concrete(ARGS)), I32Eqz, BrIf(0),
        LocalGet(2), I32Const(fields), Call(b.names["construct-site-admit"]),
        RefIsNull, I32Eqz, Return, End, I32Const(0)];
    b.function_with_locals(name, &[VALUE, VALUE], &[ValType::I32], &[(1, VALUE)], &code);
    }

}

pub(super) fn language_error_adapters(b: &mut Builder) {
    use Instruction::*;
    // Original source error adapter: retain the ABI Error descriptor/message
    // rather than substituting nil, an opaque object or a Wasm trap.
    b.function(
        "language-error-new",
        &[VALUE],
        &[VALUE],
        &[
            GlobalGet(nominal::ERROR_GLOBAL),
            LocalGet(0),
            Call(b.names["coerce-string"]),
            RefCastNonNull(HeapType::Concrete(STRING)),
            sentinel_value(NIL),
            sentinel_value(NIL),
            I32Const(0), // Identity UID, unassigned.
            RefI31,
            StructNew(8),
        ],
    );
    // Native Error adapters use rooted descriptor identity. A structurally
    // identical payload with another descriptor is not a language Error.
    let mut error_test = vec![];
    family_test(b, &mut error_test, 0);
    b.function("language-error-is", &[VALUE], &[ValType::I32], &error_test);
}
