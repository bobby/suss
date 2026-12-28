//! Cancellation-wave metric regressions using real compiled source.
//! Raw runtime/core bindings only: no bootstrap or Session private handles.
use suss_compile::portable_session::gc::*;
include!("support/async_harness.rs");

fn retiring(h: &mut Harness, key: i32) -> i32 {
    h.integer("async-invocation-retiring-count", &[Val::I32(key)])
}

#[test]
fn consumed_latch_counts_once_while_cleanup_awaits_an_uncancelled_child_across_gc() {
    let mut h = Harness::new();
    h.source("(def trace 0) (def cleanup-child nil) (def dependency (suss.internal.async/pending)) (def cleanup-input (suss.internal.async/pending)) (def initializer (suss.async/future* 88))");
    assert_eq!(h.enter(-1), 0);
    h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (def cleanup-child (suss.async/future* (suss.async/await* cleanup-input) (def trace (+ trace 1)))) (suss.async/await* cleanup-child) (def trace (+ trace 10))))))");
    assert_eq!(h.enter(2), -1);
    assert!(h.run(-1));
    assert_eq!(retiring(&mut h, -1), 0);
    assert_eq!(h.cancel(-1), 1);
    assert_eq!(retiring(&mut h, -1), 1);
    assert!(h.run(-1)); // Consumes cancellation; finally awaits its new child.
    assert_eq!(h.status("parent"), 0);
    assert_eq!(h.status("cleanup-child"), 0);
    assert_eq!(h.counts(-1).0, 2);
    assert_eq!(
        retiring(&mut h, -1),
        1,
        "consumed latch plus ordinary cleanup waiter identify one retiring owner"
    );
    assert_eq!(retiring(&mut h, 0), 0);
    assert_eq!(retiring(&mut h, 2), 0);
    assert!(h.run(-1)); // Child suspends normally; it has no cancellation latch.
    h.store.gc(None).unwrap();
    assert_eq!(retiring(&mut h, -1), 1);
    assert!(!h.run(-1));
    let input = h.source("cleanup-input");
    let nil = h.value("nil", &[]);
    assert_eq!(h.integer("future-resolve", &[input, nil]), 1);
    assert!(h.run(-1));
    assert_eq!(h.status("cleanup-child"), 1);
    assert_eq!(retiring(&mut h, -1), 1);
    assert!(h.run(-1));
    assert_eq!(h.status("parent"), 3);
    assert_eq!(h.number("trace"), 11);
    assert_eq!(retiring(&mut h, -1), 0);
    assert_eq!(h.counts(-1), (0, 0, 0));
    assert_eq!(
        h.status("initializer"),
        0,
        "scope0 never ran or received cancellation"
    );
    assert_eq!(h.enter(0), 2, "caller selection survived cleanup turns");
}

#[test]
fn active_consumed_cancellation_latch_counts_until_trap_recovery_publishes_terminal() {
    let mut h = Harness::new();
    h.source("(def trace 0) (def dependency (suss.internal.async/pending))");
    assert_eq!(h.enter(i32::MIN), 0);
    h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (def trace (+ trace 1)) ((fn [] (loop [] (recur))))))))");
    assert_eq!(h.enter(2), i32::MIN);
    assert!(h.run(i32::MIN));
    assert_eq!(h.cancel(i32::MIN), 1);
    h.store.set_fuel(100_000).unwrap();
    let error = h
        .core
        .get_func(&mut h.store, "async-run-invocation")
        .unwrap()
        .call_rooted(&mut h.store, &[Val::I32(i32::MIN)], &mut [Val::I32(0)])
        .unwrap_err();
    assert!(
        error.downcast_ref::<wasmtime::Trap>().is_some(),
        "preserve native trap: {error:?}"
    );
    assert_eq!(h.counts(i32::MIN), (1, 0, 1));
    assert_eq!(
        retiring(&mut h, i32::MIN),
        1,
        "active owner still has its consumed phase2 cancellation latch"
    );
    assert_eq!(
        h.cancel(i32::MIN),
        0,
        "consumed latch prevents duplicate acceptance"
    );
    h.store.gc(None).unwrap();
    assert_eq!(retiring(&mut h, i32::MIN), 1);
    h.store.set_fuel(1_000_000).unwrap();
    h.core
        .get_func(&mut h.store, "async-scheduler-recover")
        .unwrap()
        .call_rooted(&mut h.store, &[], &mut [])
        .unwrap();
    assert_eq!(h.status("parent"), 2);
    let payload = h.source("parent");
    let payload = h.value("future-result", &[payload]);
    assert_eq!(h.integer("async-runtime-trap-is", &[payload]), 1);
    assert_eq!(retiring(&mut h, i32::MIN), 0);
    assert_eq!(h.counts(i32::MIN), (0, 0, 0));
    assert_eq!(h.enter(0), 2, "trap recovery restored caller selection");
    assert_eq!(h.number("trace"), 1);
    assert!(!h.run(i32::MIN));
    assert_eq!(
        h.number("trace"),
        1,
        "recovery never replays cleanup effects"
    );
}

#[test]
fn active_request_is_counted_before_dispatch_and_deduplicates_ordinary_owner_rows() {
    let mut h = Harness::new();
    h.source("(def trace 0)");
    assert_eq!(h.enter(1), 0);
    // This raw runtime fixture installs private ABI bindings, not async.sus.
    h.source("(def parent (suss.async/future* (def trace (+ trace 1)) (suss.internal.async/cancel! parent) ((fn [] (loop [] (recur))))))");
    assert_eq!(h.enter(2), 1);
    h.store.set_fuel(100_000).unwrap();
    let error = h
        .core
        .get_func(&mut h.store, "async-run-invocation")
        .unwrap()
        .call_rooted(&mut h.store, &[Val::I32(1)], &mut [Val::I32(0)])
        .unwrap_err();
    assert!(error.downcast_ref::<wasmtime::Trap>().is_some());
    assert_eq!(h.counts(1), (1, 1, 1));
    assert_eq!(
        retiring(&mut h, 1),
        1,
        "active ordinary token and queued cancellation identify one owner"
    );
    assert_eq!(h.cancel(1), 0);
    assert_eq!(retiring(&mut h, 1), 1);
    h.store.gc(None).unwrap();
    assert_eq!(retiring(&mut h, 1), 1);
    h.store.set_fuel(1_000_000).unwrap();
    h.core
        .get_func(&mut h.store, "async-scheduler-recover")
        .unwrap()
        .call_rooted(&mut h.store, &[], &mut [])
        .unwrap();
    assert_eq!(retiring(&mut h, 1), 0);
    assert_eq!(h.counts(1), (0, 0, 0));
    assert_eq!(h.enter(0), 2);
    assert_eq!(h.number("trace"), 1);
    assert!(!h.run(1));
}

#[test]
fn interrupted_scoped_cancellation_publishes_whole_latch_and_retries_without_scope_aliasing() {
    let mut saw_interrupted = false;
    let mut saw_published = false;
    for budget in (0..1200).step_by(20).chain(std::iter::once(10_000)) {
        let mut h = Harness::new();
        h.source("(def trace 0) (def dependency (suss.internal.async/pending)) (def initializer (suss.async/future* 77))");
        assert_eq!(h.enter(-1), 0);
        h.source("(def parent (suss.async/future* (try (suss.async/await* dependency) (finally (def trace (+ trace 1))))))");
        assert_eq!(h.enter(2), -1);
        assert!(h.run(-1));
        h.store.set_fuel(budget).unwrap();
        let outcome = h
            .core
            .get_func(&mut h.store, "async-cancel-invocation")
            .unwrap()
            .call_rooted(&mut h.store, &[Val::I32(-1)], &mut [Val::I32(0)]);
        if outcome.is_err() {
            saw_interrupted = true;
        }
        h.store.gc(None).unwrap();
        let latched = retiring(&mut h, -1);
        assert!(latched == 0 || latched == 1, "budget={budget}");
        saw_published |= latched == 1;
        assert_eq!(h.counts(-1).0, 1);
        assert_eq!(retiring(&mut h, 0), 0);
        assert_eq!(retiring(&mut h, 2), 0);
        assert_eq!(
            h.cancel(-1),
            1 - latched,
            "partial publication cannot accept a second request, budget={budget}"
        );
        assert_eq!(retiring(&mut h, -1), 1);
        assert!(h.run(-1));
        assert_eq!(h.status("parent"), 3);
        assert_eq!(h.number("trace"), 1);
        assert_eq!(retiring(&mut h, -1), 0);
        assert_eq!(h.counts(-1), (0, 0, 0));
        assert_eq!(h.status("initializer"), 0);
        assert_eq!(h.enter(0), 2);
        assert!(!h.run(-1));
    }
    assert!(saw_interrupted && saw_published);
}
