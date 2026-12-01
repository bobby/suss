//! Static-kind variants of the repository's independent nested ownership oracle.
#[test]
fn nested_static_owned_shapes_preserve_exact_values_and_pending_sibling_lifetimes() {
    super::super::async_owned_nested::check_nested_owned_with_static(true);
}
#[test]
fn nested_static_arguments_reject_completely_before_move_and_transfer_allocation() {
    super::super::async_owned_nested::check_malformed_arguments_with_static(true);
}
#[test]
fn nested_static_native_and_vm_faults_consume_the_whole_store_without_guest_recovery() {
    super::super::async_owned_faults::check_owned_nested_faults_with_static(true);
}
