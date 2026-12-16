mod analyzer_edn_core;
mod bigint_helper;
mod compile_expr;
mod conformance;
mod core_state;
mod decimal_values;
mod math_context_constructors;
mod oracle;
mod portable_arrays;
mod portable_bitwise;
mod portable_call_site_size;
mod portable_calling_convention;
mod portable_case;
mod portable_closures;
mod portable_collection_source_analysis;
mod portable_command;
mod portable_comparator_foundations;
mod portable_comparisons;
mod portable_constructor_source_analysis;
mod portable_continuation_liveness;
mod portable_control_source_analysis;
#[cfg(not(target_family = "wasm"))]
mod portable_core_expression_dependencies;
mod portable_default_hash;
mod portable_definitions;
mod portable_dynamic_bindings;
mod portable_exceptions;
#[cfg(not(target_family = "wasm"))]
mod portable_expression_conformance;
mod portable_hir_resources;
mod portable_if_let;
mod portable_inline_predicates;
mod portable_letfn;
mod portable_literal_allocation;
mod portable_module_discovery_budget;
mod portable_modules;
mod portable_murmur;
mod portable_nominal;
mod portable_nonescaping_vectors;
mod portable_numeric_captures;
mod portable_phase_modules;
mod portable_primitive_entries;
mod portable_random;
mod portable_record_identity;
mod portable_resolution;
mod portable_sequence_observations;
mod portable_sequence_projection;
mod portable_stdlib_discovery;
mod portable_structured_control;
#[cfg(not(target_family = "wasm"))]
mod portable_symbol_conversion;
#[cfg(not(target_family = "wasm"))]
mod portable_unboxed_locals;
#[cfg(not(target_family = "wasm"))]
mod portable_value_decoder;
#[cfg(not(target_family = "wasm"))]
mod public_expression_artifacts;
mod reader_runtime;
mod record_compiler_facts;
mod shared_runtime;
mod toolchain_profile;
