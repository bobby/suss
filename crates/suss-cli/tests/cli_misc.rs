mod analyzer_edn;
mod apply_fixed_arity;
mod builtin_construction_sealed;
mod builtin_internals_sealed;
mod builtin_protocol_aliasing;
mod builtin_protocols_closed;
mod captured_fn_calls;
mod collection_invoke;
mod collection_printing;
mod comparison_operand_evaluation;
mod construction_sites;
mod core_comparator_foundations;
mod core_import;
mod core_sequence_interfaces;
mod core_sorted_interfaces;
mod dispatch_paths;
mod error_reports;
mod loop_invariant_reads;
mod map_lookups;
mod namespace_session;
mod native_host_boundary;
#[cfg(unix)]
mod native_repl_async_io;
#[cfg(unix)]
mod native_repl_async_pty;
mod numeric_operand_types;
mod object_printing;
mod persistent_repl;
mod persistent_session;
mod printer_options;
mod printing_chunks;
mod program_paths;
#[cfg(not(target_family = "wasm"))]
mod public_compiled_command;
mod queue_literal;
mod read_string;
mod record_factory_preservation;
mod record_label_preservation;
mod reduce_paths;
mod repl_default_budgets;
mod repl_helpers;
#[cfg(unix)]
mod repl_interrupt;
mod repl_value_display;
mod runtime_namespaces;
mod transient_map_storage;
mod transient_vector_append;
mod update_paths;
mod user_named_sites;
mod user_type_field_privacy;
#[cfg(not(target_family = "wasm"))]
mod usermanager_application;
mod vector_reads;
