//! Original checked nominal storage primitives for the shared ABI.
//! Internal arrays are schemas/fields/tables, not language persistent collections.
mod descriptors;
mod methods;
mod objects;

use super::*;

pub(super) const ID_GLOBAL: u32 = UNDEFINED_GLOBAL + 1;
pub(super) const ERROR_GLOBAL: u32 = ID_GLOBAL + 1;
pub(super) const SENTINEL_GLOBAL: u32 = ERROR_GLOBAL + 1;
const OBJECT: u32 = 7;

// Indices in the shared Wasm GC descriptor and instance layouts.
const DESCRIPTOR_SCHEMA: u32 = 1;
const DESCRIPTOR_METHODS: u32 = 2;
const OBJECT_DESCRIPTOR: u32 = 0;
const OBJECT_FIELDS: u32 = 1;

/// Set in the identity of descriptors created by the shipped core bootstrap:
/// their instance fields and class properties are private to core.
pub(super) const CORE_PRIVATE_BIT: i64 = 1 << 62;
/// With CORE_PRIVATE_BIT: user-facing collection classes whose whitelisted
/// static members (EMPTY, fromArray, ...) user code may read.
pub(super) const CORE_PUBLIC_STATICS_BIT: i64 = 1 << 61;
/// Every descriptor created by privileged source: its core protocols and Object
/// methods are closed to user extension, even where its fields are public.
pub(super) const CORE_CLOSED_BIT: i64 = 1 << 60;
/// With CORE_PRIVATE_BIT: core types whose constructor user code may call, as
/// Clojure's MapEntry and LazySeq constructors are public (#279).
pub(super) const CORE_CONSTRUCTIBLE_BIT: i64 = 1 << 59;
/// Runtime-built descriptors (errors, ...) have fixed identities
/// below the first counter-assigned one; they are closed to extension too.
pub(super) const FIRST_COUNTED_IDENTITY: i64 = numeric::ERROR_GLOBALS as i64 + 5;

pub(super) fn error(body: &mut Vec<Instruction<'static>>) {
    throw_error(body, "Invalid nominal operation");
}
fn guard(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32) {
    use Instruction::*;
    body.extend([
        LocalGet(local),
        RefTestNonNull(HeapType::Concrete(ty)),
        I32Eqz,
        If(BlockType::Empty),
    ]);
    error(body);
    body.push(End);
}
fn get(body: &mut Vec<Instruction<'static>>, local: u32, ty: u32, field: u32) {
    use Instruction::*;
    body.extend([
        LocalGet(local),
        RefCastNonNull(HeapType::Concrete(ty)),
        StructGet {
            struct_type_index: ty,
            field_index: field,
        },
    ]);
}
fn array(body: &mut Vec<Instruction<'static>>, local: u32) {
    body.extend([
        Instruction::LocalGet(local),
        Instruction::RefCastNonNull(HeapType::Concrete(ARGS)),
    ]);
}
fn copy_array(body: &mut Vec<Instruction<'static>>, source: u32, target: u32) {
    use Instruction::*;
    array(body, source);
    body.extend([ArrayLen, ArrayNewDefault(ARGS), LocalSet(target)]);
    array(body, target);
    body.push(I32Const(0));
    array(body, source);
    body.push(I32Const(0));
    array(body, source);
    body.extend([
        ArrayLen,
        ArrayCopy {
            array_type_index_dst: ARGS,
            array_type_index_src: ARGS,
        },
    ]);
}

pub(super) fn functions(b: &mut Builder, generic_invoke: u32) -> Vec<u32> {
    // Registration order determines the runtime function and callback indices.
    descriptors::register(b);
    let object_new = objects::allocate(b);
    let object_descriptor = descriptors::identity(b);
    objects::fields(b);
    let (method_get, method_set, class_method_get) = methods::register(b);
    let (constructor, dispatcher) = callbacks(b, generic_invoke, method_get, object_descriptor, object_new);
    let ordinary_type = descriptors::classes(b, method_get, method_set);
    descriptors::protocols(b, ordinary_type, class_method_get);
    let source_constructor = objects::source_factories(b, method_set, object_new);
    let native_functions = native_protocols::functions(b, generic_invoke, class_method_get);
    let mut functions = vec![constructor, dispatcher, ordinary_type, source_constructor];
    functions.extend(native_functions);
    functions
}

fn callbacks(b: &mut Builder, generic_invoke: u32, method_get: u32, object_descriptor: u32, object_new: u32) -> (u32, u32) {
    use Instruction::*;
    let constructor = invoke_body(b, &[LocalGet(0), LocalGet(1), Call(object_new)]);
    // Dispatch always consults the live table, including for previously created
    // instances and previously captured dispatchers.
    let mut dispatch_body = vec![
        LocalGet(1),
        I32Const(0),
        ArrayGet(ARGS),
        Call(object_descriptor),
        LocalGet(0),
        RefCastNonNull(HeapType::Concrete(ARGS)),
        I32Const(0),
        ArrayGet(ARGS),
        Call(method_get),
        LocalSet(2),
    ];
    guard(&mut dispatch_body, 2, 4);
    dispatch_body.extend([LocalGet(2), LocalGet(1), Call(generic_invoke)]);
    let dispatcher = invoke_body_with_locals(b, &[(1, VALUE)], &dispatch_body);
    for (name, callback, minimum) in [
        ("constructor-new", constructor, 0),
        ("protocol-dispatcher-new", dispatcher, 1),
    ] {
        let mut body = vec![];
        if name == "constructor-new" {
            body.extend([LocalGet(0), Call(b.names["numeric-class-index"]), I32Const(0), I32GeS, If(BlockType::Empty)]);
            error(&mut body);
            body.push(End);
        }
        guard(&mut body, 0, DESCRIPTOR);
        get(&mut body, 0, DESCRIPTOR, 1);
        body.push(LocalSet(2));
        guard(&mut body, 2, ARGS);
        array(&mut body, 2);
        body.extend([
            ArrayLen,
            LocalSet(1),
            LocalGet(1),
            I32Const(minimum),
            I32LtU,
            If(BlockType::Empty),
        ]);
        error(&mut body);
        body.push(End);
        body.push(LocalGet(0));
        if minimum == 1 {
            // A protocol dispatcher is not a constructor. Keep its environment
            // distinct so constructor-descriptor rejects it before field use.
            body.push(ArrayNewFixed {
                array_type_index: ARGS,
                array_size: 1,
            });
        }
        body.extend([
            RefFunc(callback),
            LocalGet(1),
            LocalGet(1),
            Call(b.names["closure-new"]),
        ]);
        b.function_with_locals(
            name,
            &[VALUE],
            &[VALUE],
            &[(1, ValType::I32), (1, VALUE)],
            &body,
        );
    }
    // closure-environment rejects a non-closure with the same error (#378).
    let mut body = vec![LocalGet(0), Call(b.names["numeric-class-index"]), I32Const(0), I32GeS,
        If(BlockType::Empty), LocalGet(0), Return, End,
        LocalGet(0), Call(b.names["closure-environment"])];
    body.push(LocalSet(1));
    guard(&mut body, 1, DESCRIPTOR);
    body.push(LocalGet(1));
    b.function_with_locals(
        "constructor-descriptor",
        &[VALUE],
        &[VALUE],
        &[(1, VALUE)],
        &body,
    );
    // Source type values are callable, but ordinary calls do not construct an
    // instance. Dotted/new lowering uses constructor-new separately.
    (constructor, dispatcher)
}

fn invoke_body(b: &mut Builder, instructions: &[Instruction<'_>]) -> u32 {
    invoke_body_with_locals(b, &[], instructions)
}
fn invoke_body_with_locals(
    b: &mut Builder,
    locals: &[(u32, ValType)],
    instructions: &[Instruction<'_>],
) -> u32 {
    let index = b.count;
    b.functions.function(INVOKE);
    let mut body = Function::new(locals.iter().copied());
    for instruction in instructions {
        body.instruction(instruction);
    }
    body.instruction(&Instruction::End);
    b.code.function(&body);
    b.count += 1;
    index
}
