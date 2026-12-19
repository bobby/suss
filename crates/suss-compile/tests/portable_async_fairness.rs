//! Execute cooperative compiler backedges alongside genuinely pending I/O.
//! Fuel bounds failures; normal FIFO yields, not fuel traps, provide fairness.
include!("support/async_harness.rs");

impl Harness {
    fn bind_number(&mut self, name: &str, value: i64) {
        let boxed = self.value("long-box", &[Val::I64(value)]);
        self.bind(name, boxed);
    }
}

#[test]
fn computing_loop_yields_to_completed_pending_io_before_cpu_finishes() {
    let mut h = Harness::new();
    let dependency = h.value("future-pending-new", &[]);
    h.bind("dependency", dependency.clone());
    h.bind_number("counter", 0);
    let io = h.source("(suss.async/future* (+ 1 (suss.async/await* test/dependency)))");
    h.turn();
    assert_eq!(h.integer("future-status", &[io.clone()]), 0);
    let cpu = h.source("(suss.async/future* (loop [n 0] (if (< n 128) (do (def counter (+ test/counter 1)) (recur (+ n 1))) n)))");
    let completed = h.value("long-box", &[Val::I64(41)]);
    assert_eq!(h.integer("future-resolve", &[dependency, completed]), 1);
    // CPU was queued first. It must return normally at its first backedge,
    // placing its next quantum behind the now completed I/O continuation.
    h.turn();
    assert_eq!(h.number("test/counter"), 1);
    assert_eq!(h.integer("future-status", &[cpu.clone()]), 0);
    h.store.gc(None).unwrap();
    h.turn();
    assert_eq!(h.ready_number(&io), 42);
    assert_eq!(h.integer("future-status", &[cpu.clone()]), 0);
    assert_eq!(h.number("test/counter"), 1);
    for _ in 0..128 {
        h.store.gc(None).unwrap();
        h.turn();
        let (rows, queue) = h.scheduler_counts();
        assert!(
            rows <= 4 && queue <= 2,
            "yield roots must stay bounded: {rows}/{queue}"
        );
    }
    assert_eq!(h.ready_number(&cpu), 128);
    assert_eq!(h.number("test/counter"), 128);
    assert_eq!(h.scheduler_counts(), (0, 0));
    assert_eq!(h.integer("async-scheduler-run-one", &[]), 0);
}

#[test]
fn loop_yield_preserves_parallel_parameters_capture_dynamic_and_finally_across_gc() {
    let mut h = Harness::new();
    h.bind_number("v", 1);
    h.source("(def ^:dynamic v v)");
    h.bind_number("trace", 0);
    h.bind_number("cleanup", 0);
    let owner = h.source("(let [captured 7] (suss.async/future* (binding [test/v 5] (try (loop [n 0 a 1 b 2] (if (< n 4) (do (def trace (+ test/trace test/v)) (recur (+ n 1) b a)) (+ captured (+ (* a 10) b)))) (finally (def cleanup (+ test/cleanup 1)))))))");
    for quantum in 1..=4 {
        h.turn();
        assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
        assert_eq!(h.number("test/trace"), quantum * 5);
        assert_eq!(h.number("test/v"), 1);
        assert_eq!(h.number("test/cleanup"), 0);
        h.store.gc(None).unwrap();
    }
    h.turn();
    assert_eq!(h.ready_number(&owner), 19);
    assert_eq!(h.number("test/v"), 1);
    assert_eq!(h.number("test/cleanup"), 1);
    assert_eq!(h.scheduler_counts(), (0, 0));
}

#[test]
fn cancellation_at_yield_does_not_replay_loop_and_waits_for_rooted_cleanup() {
    let mut h = Harness::new();
    let cleanup = h.value("future-pending-new", &[]);
    h.bind("cleanup", cleanup.clone());
    h.bind_number("counter", 0);
    h.bind_number("caught", 0);
    h.bind_number("cleaned", 0);
    let owner = h.source("(suss.async/future* (try (loop [n 0] (if (< n 128) (do (def counter (+ test/counter 1)) (recur (+ n 1))) n)) (catch :default e (def caught 100)) (finally (suss.async/await* test/cleanup) (def cleaned (+ test/cleaned 1)))))");
    h.turn();
    assert_eq!(h.number("test/counter"), 1);
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 1);
    assert_eq!(h.integer("async-task-cancel", &[owner.clone()]), 0);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 0);
    assert_eq!(h.number("test/counter"), 1);
    assert_eq!(h.number("test/caught"), 0);
    assert_eq!(h.number("test/cleaned"), 0);
    h.store.gc(None).unwrap();
    let value = h.value("long-box", &[Val::I64(0)]);
    assert_eq!(h.integer("future-resolve", &[cleanup, value]), 1);
    h.turn();
    assert_eq!(h.integer("future-status", &[owner.clone()]), 3);
    h.checked_language_error("future-result", &[owner]);
    assert_eq!(h.number("test/counter"), 1);
    assert_eq!(h.number("test/caught"), 0);
    assert_eq!(h.number("test/cleaned"), 1);
    assert_eq!(h.scheduler_counts(), (0, 0));
}
