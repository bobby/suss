//! Original Suss static-kind variants of the established owned cancellation oracle.
#[test]
fn static_owned_results_retire_across_source_cancellation_and_awaited_cleanup_with_pending_sibling() {
    for cleanup in [None, Some(false), Some(true)] {
        super::super::check_cancelled_owned_profile_with_static(cleanup, true);
    }
}
