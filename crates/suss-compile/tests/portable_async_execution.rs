//! Execute compiler-generated source continuations against the shared GC runtime.
//! These focused gates do not constitute M3 acceptance.
include!("support/async_harness.rs");

#[test]
fn actual_pending_await_preserves_capture_and_resumes_after_gc() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    let owner = h.source(
        "(let [captured 10] (suss.async/future* (+ captured (suss.async/await* test/dependency))))",
    );
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
    h.store.gc(None).unwrap();
    let value = h.value("long-box", &[Val::I64(32)]);
    assert_eq!(h.integer("future-resolve", &[dependency, value]), 1);
    h.turn();
    assert_eq!(h.ready_number(&owner), 42);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn a_future_created_inside_letfn_keeps_its_peer_group_across_await_and_gc() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    let owner = h.source("(letfn* [f (fn [] (suss.async/future* (+ 1 (suss.async/await* test/dependency) (g)))) g (fn [] 9)] (f))");
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.store.gc(None).unwrap();
    let value = h.value("long-box", &[Val::I64(32)]);
    assert_eq!(h.integer("future-resolve", &[dependency, value]), 1);
    h.turn();
    assert_eq!(h.ready_number(&owner), 42);
}

#[test]
fn nested_future_and_consecutive_awaits_execute_compiled_states() {
    let mut h = Harness::new();
    let owner = h.source("(suss.async/future* (let [first (suss.async/await* (suss.async/future* 20))] (+ first (suss.async/await* (suss.async/future* 22)))))");
    for _ in 0..5 {
        h.turn();
        h.store.gc(None).unwrap();
    }
    assert_eq!(h.ready_number(&owner), 42);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn pending_nested_try_binding_and_finally_await_preserve_roots_and_caller() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind("cleanup", cleanup.clone());
    let one = h.value("long-box", &[Val::I64(1)]);
    h.bind("v", one);
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (binding [test/v 7] (try (try (+ (suss.async/await* test/dependency) test/v) (finally (set! test/trace 5))) (finally (suss.async/await* test/cleanup) (set! test/trace test/v)))))");
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    // Runtime turn restoration must make the caller's binding observable now.
    let caller = h.source("test/v");
    assert_eq!(
        long_value(&mut h.store, &caller),
        1
    );
    h.store.gc(None).unwrap();
    let eleven = h.value("long-box", &[Val::I64(11)]);
    assert_eq!(h.integer("future-resolve", &[dependency, eleven]), 1);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    let inner_cleanup = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &inner_cleanup),
        5
    );
    h.store.gc(None).unwrap();
    let zero = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, zero]), 1);
    h.turn();
    assert_eq!(h.ready_number(&owner), 18);
    let outer_cleanup = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &outer_cleanup),
        7
    );
    let caller = h.source("test/v");
    assert_eq!(
        long_value(&mut h.store, &caller),
        1
    );
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn failed_dependency_enters_handler_then_pending_cleanup_and_keeps_payload() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind("cleanup", cleanup.clone());
    let owner = h.source("(let [captured 10] (suss.async/future* (try (suss.async/await* test/dependency) (catch :default payload (+ captured payload)) (finally (suss.async/await* test/cleanup)))))");
    h.turn();
    let payload = h.value("long-box", &[Val::I64(32)]);
    assert_eq!(h.integer("future-reject", &[dependency, payload]), 1);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.store.gc(None).unwrap();
    let zero = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, zero]), 1);
    h.turn();
    assert_eq!(h.ready_number(&owner), 42);
}

#[test]
fn invalid_await_registration_throws_to_catch_and_finally_executes_once() {
    let mut h = Harness::new();
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (try (suss.async/await* 42) (catch :default e 7) (finally (set! test/trace (+ test/trace 1)))))");
    h.turn();
    assert_eq!(h.ready_number(&owner), 7);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        1
    );
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn body_throw_is_caught_but_cleanup_throw_overrides_the_pending_result_once() {
    let mut h = Harness::new();
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (try (throw 2) (catch :default payload (+ payload 5)) (finally (set! test/trace (+ test/trace 1)) (throw 9))))");
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 2);
    let payload = h.value("future-result", &[owner]);
    assert_eq!(
        long_value(&mut h.store, &payload),
        9
    );
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        1
    );
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn cancelled_dependency_is_catchable_and_suspended_finally_completes_once() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind("cleanup", cleanup.clone());
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (try (suss.async/await* test/dependency) (catch :default payload (if (suss.bootstrap/nil? payload) (throw 99) 7)) (finally (suss.async/await* test/cleanup) (set! test/trace (+ test/trace 1)))))");
    h.turn();
    assert_eq!(h.integer("future-cancel", &[dependency]), 1);
    h.turn();
    // Cancelled dependency is an await failure, not a request to cancel owner.
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        0
    );
    h.store.gc(None).unwrap();
    let zero = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, zero]), 1);
    h.turn();
    assert_eq!(h.ready_number(&owner), 7);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        1
    );
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn own_cancel_bypasses_catch_and_waits_for_finally_before_terminal_cancel() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind("cleanup", cleanup.clone());
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (try (suss.async/await* test/dependency) (catch :default payload (set! test/trace 100)) (finally (suss.async/await* test/cleanup) (set! test/trace (+ test/trace 1)))))");
    h.turn();
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 1);
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 0);
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        0
    );
    h.store.gc(None).unwrap();
    // The old body registration must not resume after cancellation replaced it.
    let stale = h.value("long-box", &[Val::I64(99)]);
    assert_eq!(h.integer("future-resolve", &[dependency, stale]), 1);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
    let zero = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, zero]), 1);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 3);
    h.checked_language_error("future-result", &[owner.clone()]);
    assert_eq!(h.integer("future-status", &[owner.clone()]), 3);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        1
    );
    assert_eq!(h.integer("async-task-cancel", &[owner]), 0);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn own_cancel_before_first_turn_does_not_execute_body_or_enter_finally() {
    let mut h = Harness::new();
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner =
        h.source("(suss.async/future* (try (set! test/trace 10) (finally (set! test/trace 100))))");
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 1);
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.store.gc(None).unwrap();
    h.turn();
    assert_eq!(h.integer("future-status", &[owner]), 3);
    let trace = h.source("test/trace");
    assert_eq!(
        long_value(&mut h.store, &trace),
        0
    );
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn owner_cancellation_waits_for_cleanup_and_retires_old_dependency() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind("cleanup", cleanup.clone());
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (try (suss.async/await* test/dependency) (catch :default e (set! test/trace 99)) (finally (suss.async/await* test/cleanup) (set! test/trace (+ test/trace 1)))))");
    h.turn();
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 1);
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 0);
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 0);
    h.store.gc(None).unwrap();
    let value = h.value("long-box", &[Val::I64(42)]);
    assert_eq!(h.integer("future-resolve", &[dependency, value]), 1);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
    let value = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, value]), 1);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 3);
    assert_eq!(h.integer("async-task-cancel", &[owner]), 0);
    let trace = h.source("test/trace");
    let object = trace;
    assert_eq!(long_value(&mut h.store, &object), 1);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn cancellation_during_pending_finally_preserves_remaining_cleanup_and_override() {
    for throws in [false, true] {
        let mut h = Harness::new();
        let cleanup = h.value("future-pending-new", &[]);
        h.bind("cleanup", cleanup.clone());
        let zero = h.value("long-box", &[Val::I64(0)]);
        h.bind("trace", zero);
        let end = if throws { "(throw 9)" } else { "nil" };
        let owner = h.source(&format!("(suss.async/future* (try 42 (finally (suss.async/await* test/cleanup) (set! test/trace (+ test/trace 1)) {end})))"));
        h.turn();
        assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
        assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 1);
        assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 0);
        // A cancellation notification turn may run, but may not finish cleanup.
        h.integer("async-scheduler-run-one", &[]);
        assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
        h.store.gc(None).unwrap();
        let zero = h.value("long-box", &[Val::I64(0)]);
        assert_eq!(h.integer("future-resolve", &[cleanup, zero]), 1);
        h.turn();
        assert_eq!(h.integer("future-status", &[owner.clone()]), if throws { 2 } else { 3 });
        if throws {
            let payload = h.value("future-result", &[owner]);
            let object = payload;
            assert_eq!(long_value(&mut h.store, &object), 9);
        }
        let trace = h.source("test/trace");
        let object = trace;
        assert_eq!(long_value(&mut h.store, &object), 1);
        assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
    }
}

#[test]
fn cpu_backedges_yield_to_completed_dependency_and_preserve_loop_state() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    let worker = h.source("(suss.async/future* (loop [n 0] (if (< n 20) (recur (+ n 1)) n)))");
    let waiter = h.source("(suss.async/future* (suss.async/await* test/dependency))");
    h.turn(); // worker yields instead of finishing all iterations
    assert_eq!(h.integer("future-status", &[worker.clone()]), 0);
    h.turn(); // waiter registers while worker stays queued
    let value = h.value("long-box", &[Val::I64(42)]);
    assert_eq!(h.integer("future-resolve", &[dependency, value]), 1);
    for _ in 0..3 {
        if h.integer("future-status", &[waiter.clone()]) == 1 { break; }
        h.turn();
        h.store.gc(None).unwrap();
        let (registrations, queued) = h.scheduler_counts();
        assert!(registrations <= 4 && queued <= 2, "yield roots must remain bounded: {registrations}/{queued}");
    }
    assert_eq!(h.ready_number(&waiter), 42);
    assert_eq!(h.integer("future-status", &[worker.clone()]), 0);
    for _ in 0..24 {
        if h.integer("future-status", &[worker.clone()]) == 1 { break; }
        h.turn();
        h.store.gc(None).unwrap();
        let (registrations, queued) = h.scheduler_counts();
        assert!(registrations <= 4 && queued <= 2, "yield roots must remain bounded: {registrations}/{queued}");
    }
    assert_eq!(h.ready_number(&worker), 20);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn yields_preserve_catch_payload_cleanup_outcome_and_dynamic_frame() {
    let mut h = Harness::new();
    let one = h.value("long-box", &[Val::I64(1)]);
    h.bind("v", one);
    let zero = h.value("long-box", &[Val::I64(0)]);
    h.bind("trace", zero);
    let owner = h.source("(suss.async/future* (binding [test/v 7] (try (throw 22) (catch :default payload (loop [n 0] (if (< n 20) (recur (+ n 1)) (+ payload n)))) (finally (loop [n 0] (if (< n 10) (recur (+ n 1)) (set! test/trace test/v)))))))");
    for _ in 0..36 {
        if h.integer("future-status", &[owner.clone()]) == 1 { break; }
        h.turn();
        h.store.gc(None).unwrap();
        let caller = h.source("test/v");
        let object = caller;
        assert_eq!(long_value(&mut h.store, &object), 1);
    }
    assert_eq!(h.ready_number(&owner), 42);
    let trace = h.source("test/trace");
    let object = trace;
    assert_eq!(long_value(&mut h.store, &object), 7);
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}
