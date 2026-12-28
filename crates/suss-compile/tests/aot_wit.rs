#[cfg(not(target_family = "wasm"))]
mod compiled_wit_export_groups;
#[cfg(not(target_family = "wasm"))]
mod compiled_wit_mixed_imports;
#[cfg(not(target_family = "wasm"))]
mod compiled_wit_mixed_resources;
mod component;
#[cfg(not(target_family = "wasm"))]
mod optimize_component;
#[cfg(not(target_family = "wasm"))]
#[path = "support/endpoint_gates.rs"]
mod endpoint_gates;
mod portable_aot;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_lists;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_options;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_strings;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_borrows;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_char;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_composites;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_error_context;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_authority;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_pending;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_readers;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_sdk_control;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_values;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_future_writes;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_imports;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_indirect;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_interface_imports;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_local_resource_contexts;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_local_resources;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_numbers;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_resource_contexts;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_resource_dependencies;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_resource_exports;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_resources;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_review_regressions;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_streams;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_type_exports;
#[cfg(not(target_family = "wasm"))]
mod portable_aot_wit_value_shapes;
mod runtime_dynamic_switch;
#[cfg(not(target_family = "wasm"))]
#[path = "support/typed_endpoints.rs"]
mod typed_endpoints;
#[cfg(not(target_family = "wasm"))]
#[path = "support/typed_wit.rs"]
mod typed_wit;
#[cfg(not(target_family = "wasm"))]
mod wit_interop_malformed_responses;
#[cfg(not(target_family = "wasm"))]
mod wit_interop_rust_guest;
#[cfg(not(target_family = "wasm"))]
mod wit_interop_rust_resources;
#[cfg(not(target_family = "wasm"))]
mod whole_program;
