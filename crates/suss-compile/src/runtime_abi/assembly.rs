//! Section order and function registration for the import-free core runtime.
use super::*;

pub(super) fn build_module() -> Runtime {
    let helper = numeric::helper();
    let numeric_info = helper.info();
    let mut builder = Builder {
        signatures: Signatures::new(),
        types: helper.types,
        functions: helper.functions,
        exports: ExportSection::new(),
        code: helper.code,
        count: helper.function_count,
        next_type: helper.type_count,
        names: std::collections::BTreeMap::new(),
    };

    let (global_inputs, declared_functions) = register_functions(&mut builder, numeric_info);
    let elements = declared_elements(declared_functions);
    let tags = exception_tag(&mut builder);
    let globals = globals::initialize(&mut builder, numeric_info.stack_top, global_inputs);
    finish(builder, helper.memory, helper.data, tags, globals, elements, numeric_info.stack_global)
}

/// Preserve the function/type declaration order, including typed entries
/// whose signatures reference types introduced by a preceding family.
fn register_functions(b: &mut Builder, numeric_info: numeric::Info) -> (globals::Inputs, Vec<u32>) {
    use Instruction::*;
    let (throw, throw_observer_type) = throw_observer::functions(b);
    assert_eq!(throw, THROW_FUNCTION, "the numeric helper's function count changed");
    let native_identity_type = native_identity::declare(b);
    let native_values_type = native_values::declare(b);
    for (name, sentinel) in [("nil", NIL), ("false", FALSE), ("true", TRUE)] {
        b.function(name, &[], &[VALUE], &[sentinel_value(sentinel)]);
    }
    b.function(
        "number-box",
        &[ValType::F64],
        &[VALUE],
        &[LocalGet(0), StructNew(NUMBER)],
    );
    bigints::representation(b);
    let ratio_double_type = ratios::declare(b);
    let (decimal_double_type, decimal_context_type) = decimals::declare(b);
    longs::intrinsics(b);
    numeric::reserve_scratch(b, numeric_info);
    bigints::arithmetic(b);
    bigints::multiplication(b, numeric_info);
    bigints::integer_functions(b);
    bigints::division(b);
    bigints::string(b);
    ratios::functions(b);
    let decimal_double = decimals::functions(b, numeric_info);
    longs::arithmetic(b);
    longs::string(b);
    longs::append(b);
    longs::string_hash(b);
    longs::hash_unencoded_chars(b);
    longs::functions(b);
    longs::hash(b);
    case_hash::intrinsics(b);
    longs::boxed_subtractions(b);
    longs::parse(b);

    scalar_storage::strings_and_args(b);
    let dispatch::Universal { invoke: generic_invoke, entries: mut universal_entries } = dispatch::universal(b);
    let binding_entries = bindings::functions(b);
    decimals::late_functions(b);
    let coercion_types = coercions::declare(b);
    error_constructors::canonical_test_function(b);
    numeric::intrinsics(b, numeric_info, coercion_types);
    let ratio_double = ratios::late_functions(b);
    let primitives = numeric_operands::intrinsics(b);
    extrema::intrinsics(b);
    bitwise::intrinsics(b);
    numeric_hash::intrinsics(b);
    identity_hash::intrinsics(b);
    numeric_classes::functions(b);
    // Casts come before arrays, as packed primitive arrays convert with them.
    let bitwise_functions = bitwise::functions(b);
    decimals::constructor(b);
    decimals::context_constructor(b);
    parse_long::function(b);
    packed_arrays::functions(b);
    let mut declared_functions = arithmetic::functions(b, primitives);
    declared_functions.push(binding_entries.getter);
    declared_functions.extend(arrays::functions(b));
    maps::functions(b);
    chunks::functions(b);
    transient_vectors::functions(b);
    transient_maps::functions(b);
    missing_methods::function(b, generic_invoke);
    declared_functions.extend(nominal::functions(b, generic_invoke));

    bindings::metadata_define(b);
    numeric_classes::instance_function(b);
    dispatch::callable(b, generic_invoke);
    keyword_intern::keyword_intern(b);
    keyword_intern::keyword_test(b);
    let try_invoke = exceptions::functions(b, generic_invoke);
    declared_functions.extend(dynamic::functions(b, binding_entries.restore, try_invoke));
    declared_functions.extend(predicates::functions(b));
    declared_functions.extend(comparisons::functions(b, coercion_types));
    declared_functions.extend(bitwise_functions);
    declared_functions.extend(named_properties::functions(b));
    named_properties::constructor_guard(b);

    named_sites::field_slot(b);
    error_constructors::language_error_adapters(b);
    named_sites::named_site_get(b);
    named_sites::user_named_site_get(b);
    named_sites::named_site_set(b);
    scalar_storage::string_join(b);
    dispatch::fn_fixed_arity(b);
    declared_functions.extend(array_classes::functions(b));
    let async_wake_type = continuation::declare_wake(b);
    continuation::intrinsics(b);
    let error_callback = error_constructors::callback(b);
    declared_functions.push(error_callback);
    declared_functions.extend(range_errors::functions(b, error_callback));
    error_constructors::functions(b, error_callback);
    type_values::functions(b);
    numeric_classes::instance_site_test(b);
    declared_functions.extend(dispatch::call_site_functions(b));
    declared_functions.extend(apply::functions(b));
    *universal_entries.last_mut().expect("universal spread") = b.names["universal-spread"];
    let coercion_functions = coercions::functions(b);
    declared_functions.extend(coercion_functions);

    (globals::Inputs {
        universal_entries, ratio_double_type, ratio_double,
        decimal_double_type, decimal_double, decimal_context_type,
        native_identity_type, native_values_type, async_wake_type, throw_observer_type,
        coercion_types, coercion_functions,
    }, declared_functions)
}

fn declared_elements(functions: Vec<u32>) -> ElementSection {
    let mut elements = ElementSection::new();
    elements.declared(Elements::Functions(Cow::Owned(functions)));
    elements
}

fn exception_tag(b: &mut Builder) -> TagSection {
    let mut tags = TagSection::new();
    tags.tag(TagType {
        kind: TagKind::Exception,
        func_type_idx: b.next_type,
    });
    b.types.ty().function([VALUE], []);
    // The Macro observer appends a setter after the exception-tag signature.
    b.next_type += 1;
    tags
}

fn finish(
    mut b: Builder,
    memory: MemorySection,
    data: DataSection,
    tags: TagSection,
    globals: GlobalSection,
    elements: ElementSection,
    numeric_stack_global: u32,
) -> Runtime {
    b.exports.export("protocol-epoch", ExportKind::Global, PROTOCOL_EPOCH_GLOBAL);
    b.exports
        .export("dynamic-frame", ExportKind::Global, dynamic::CURRENT);
    b.exports
        .export("numeric-scratch-memory", ExportKind::Memory, 0);
    b.exports.export(
        "numeric-stack-pointer",
        ExportKind::Global,
        numeric_stack_global,
    );
    b.exports.export("language-exception", ExportKind::Tag, 0);
    let mut runtime = Module::new();
    runtime
        .section(&b.types)
        .section(&b.functions)
        .section(&memory)
        .section(&tags)
        .section(&globals)
        .section(&b.exports)
        .section(&elements)
        .section(&b.code)
        .section(&data)
        .section(&Manifest::default().section());
    // Function names for profilers, as emitted modules give them (#443).
    if function_names_wanted() {
        let mut named: Vec<_> = b.names.iter().map(|(name, index)| (*index, name.clone())).collect();
        named.sort();
        named.dedup_by_key(|(index, _)| *index);
        let mut map = wasm_encoder::NameMap::new();
        for (index, name) in &named {
            map.append(*index, name);
        }
        let mut section = wasm_encoder::NameSection::new();
        section.functions(&map);
        runtime.section(&section);
    }
    Runtime { bytes: runtime.finish(), signatures: b.signatures }
}
