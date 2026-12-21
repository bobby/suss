//! Execution regressions for M9-03 (#38): explicit backpressured adapters
//! between CSP channels and suss.async futures, streams, and deterministic
//! WASI clock timeouts.
use suss_compile::{
    portable_macros::CompiledMacros,
    portable_session::{Session, sentinel_tag},
    runtime_abi,
};

fn session() -> (Session, CompiledMacros) {
    let mut session = Session::new_repl().unwrap();
    session.set_operation_fuel(500_000_000);
    let mut macros = CompiledMacros::new().unwrap();
    session
        .eval_with_macros(
            "(ns csp-adapters-test
               (:require [suss.async]
                         [suss.core.async :as a])
               (:require-macros [suss.async :refer [future await]]
                                [suss.core.async :as a :refer [go go-loop <! >! alts! alt!]]))",
            &mut macros,
        )
        .unwrap();
    (session, macros)
}

fn drain(session: &mut Session) {
    let mut turns = 0;
    while session.run_async_turn().unwrap() {
        turns += 1;
        assert!(turns < 20_000, "async scheduler did not quiesce");
    }
}

fn assert_true(session: &mut Session, source: &str) {
    let value = session.eval(source).unwrap();
    session.collect().unwrap();
    session
        .inspect(&value, |mut store, value| {
            assert_eq!(
                sentinel_tag(&mut store, &value)?,
                Some(runtime_abi::TRUE as u32),
                "{source}"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn future_and_channel_adapters_preserve_values_nil_errors_and_cancellation() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        ;; Resolved value (including nil!) and rejected error preserved via [:ok v] / [:err ex].
        (def c-ok (a/future->chan (suss.async/resolved 42)))
        (def c-nil (a/future->chan (suss.async/resolved nil)))
        (def c-err (a/future->chan (suss.async/rejected :bad-input)))

        ;; Upstream cancellation closes the channel without value.
        (def p-cancel (suss.async/completion))
        (def c-cancel (a/future->chan p-cancel))
        (suss.async/cancel! p-cancel)

        ;; Downstream close! cancels the underlying future!
        (def p-down (suss.async/completion))
        (def c-down (a/future->chan p-down))
        (a/close! c-down)
        (def down-status (suss.internal.async/status p-down))

        ;; chan->future round-trip and cancellation without swallowing values.
        (def src (a/chan 1))
        (def f-cancel (a/chan->future src))
        (suss.async/cancel! f-cancel)
        (a/offer! src :kept)
        (def f-kept (a/chan->future src))

        ;; chan->future with {:unwrap-result true} re-throws :err, resolves :ok,
        ;; passes through short vectors, and cancels pending take cleanly.
        (def res-ch (a/chan 4))
        (a/offer! res-ch [:ok :yay])
        (a/offer! res-ch [:err :boom])
        (a/offer! res-ch [])
        (a/offer! res-ch [:ok])
        (def f-unwrapped-ok (a/chan->future res-ch {:unwrap-result true}))
        (def f-unwrapped-err (a/chan->future res-ch {:unwrap-result true}))
        (def f-unwrapped-empty (a/chan->future res-ch {:unwrap-result true}))
        (def f-unwrapped-short (a/chan->future res-ch {:unwrap-result true}))

        (def unwrap-cancel-ch (a/chan 1))
        (def f-unwrap-cancel (a/chan->future unwrap-cancel-ch {:unwrap-result true}))
        (suss.async/cancel! f-unwrap-cancel)
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    s.eval("(a/offer! unwrap-cancel-ch [:ok :preserved-after-cancel])")
        .unwrap();
    assert_true(&mut s, "(= (a/poll! c-ok) [:ok 42])");
    assert_true(&mut s, "(= (a/poll! c-nil) [:ok nil])");
    assert_true(&mut s, "(= (a/poll! c-err) [:err :bad-input])");
    assert_true(
        &mut s,
        "(and (a/closed? c-cancel) (nil? (a/poll! c-cancel)))",
    );
    assert_true(&mut s, "(== down-status 3)");
    assert_true(&mut s, "(== (suss.internal.async/status f-kept) 1)");
    assert_true(&mut s, "(= (suss.internal.async/result f-kept) :kept)");
    assert_true(
        &mut s,
        "(= (suss.internal.async/result f-unwrapped-ok) :yay)",
    );
    assert_true(
        &mut s,
        "(and (== (suss.internal.async/status f-unwrapped-err) 2) (= (suss.internal.async/result f-unwrapped-err) :boom))",
    );
    assert_true(
        &mut s,
        "(= (suss.internal.async/result f-unwrapped-empty) [])",
    );
    assert_true(
        &mut s,
        "(= (suss.internal.async/result f-unwrapped-short) [:ok])",
    );
    assert_true(
        &mut s,
        "(= (a/poll! unwrap-cancel-ch) [:ok :preserved-after-cancel])",
    );
}

#[test]
fn stream_adapters_preserve_backpressure_eof_errors_and_early_close() {
    let (mut s, mut macros) = session();
    // 1. Stream -> bounded channel -> Stream round-trip with strict backpressure (capacity 1).
    s.eval_with_macros(
        r#"
        (def pair1 (suss.async/stream-pair 1))
        (def r1 (first pair1))
        (def w1 (second pair1))
        (def pair2 (suss.async/stream-pair 1))
        (def r2 (first pair2))
        (def w2 (second pair2))
        (def mid (a/chan 1))
        (def written (atom 0))

        ;; Producer writes 10 items into w1, tracking progress.
        (def prod-fut
          (future
            (loop [i 1]
              (when (<= i 10)
                (await (suss.async/write-chunk w1 [(* i 10)]))
                (swap! written inc)
                (recur (inc i))))
            (suss.async/close! w1)
            :done))

        ;; Explicit adapters bridge r1 -> mid -> w2 with chunk-size 1 (no unbounded buffer).
        (def p1 (a/stream-reader->chan r1 mid 1))
        (def p2 (a/chan->stream-writer mid w2 1))

        ;; Before anyone reads r2, backpressure prevents the producer from writing all 10 items!
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(< @written 10)");

    // Now drain r2 and verify all 10 items arrive in order and EOF propagates.
    s.eval_with_macros(
        r#"
        (def collected
          (future
            (loop [acc []]
              (let [chunk (await (suss.async/read-chunk r2 1))]
                (if (suss.async/stream-eof? chunk)
                  acc
                  (recur (into acc chunk)))))))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(= (suss.internal.async/result collected) [10 20 30 40 50 60 70 80 90 100])",
    );
    assert_true(&mut s, "(a/closed? mid)");

    // 2. Upstream stream failure propagates via ex-handler and closes channel cleanly.
    s.eval_with_macros(
        r#"
        (def paire (suss.async/stream-pair 2))
        (def re (first paire))
        (def we (second paire))
        (def err-ch (a/chan 2))
        (def pe (a/stream-reader->chan re err-ch 1 (fn [ex] [:stream-err ex])))
        (suss.async/fail! we :upstream-fault)
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= (a/poll! err-ch) [:stream-err :upstream-fault])");
    assert_true(&mut s, "(a/closed? err-ch)");

    // 3. Downstream early close stops pumping and closes upstream reader.
    s.eval_with_macros(
        r#"
        (def pairc (suss.async/stream-pair 1))
        (def rc (first pairc))
        (def wc (second pairc))
        (def short-ch (a/chan 1))
        (def pc (a/stream-reader->chan rc short-ch 1))
        (a/close! short-ch)
        (def late-write (suss.async/write-chunk wc [:a]))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(== (suss.internal.async/status pc) 1)");
}

#[test]
fn deterministic_timeout_requires_clock_capability_and_works_with_injected_clock() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        ;; Pure world without clock capability diagnoses cleanly.
        (def no-clock-err
          (try
            (a/timeout 10)
            false
            (catch Exception e
              (some? (re-find #"monotonic-clock" (ex-message e))))))

        ;; Explicit deterministic clock capability (modeling wasi:clocks/monotonic-clock#wait-for).
        (def recorded-ns (atom nil))
        (def timer-comp (suss.async/completion))
        (def fake-wait-for
          (fn [ns]
            (reset! recorded-ns ns)
            timer-comp))

        (def t-ch (a/timeout 25 fake-wait-for))
        (def open-before (not (a/closed? t-ch)))
        (def waiter (go (let [v (<! t-ch)] [:fired v])))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "no-clock-err");
    assert_true(&mut s, "(= @recorded-ns 25000000)");
    assert_true(&mut s, "open-before");
    assert_true(&mut s, "(not (a/closed? waiter))");

    // Advance the deterministic clock: timeout channel closes and waiter wakes with nil.
    s.eval("(suss.async/resolve! timer-comp nil)").unwrap();
    drain(&mut s);
    assert_true(&mut s, "(a/closed? t-ch)");
    assert_true(&mut s, "(= (a/poll! waiter) [:fired nil])");

    // Binding *clock-wait-for* enables 1-arity (a/timeout ms) in WASI worlds.
    s.eval_with_macros(
        r#"
        (def tc2 (suss.async/completion))
        (def t2
          (binding [a/*clock-wait-for* (fn [_ns] tc2)]
            (a/timeout 5)))
        ;; Closing timeout early cancels the underlying clock wait!
        (a/close! t2)
        (def t2-cancelled (== (suss.internal.async/status tc2) 3))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "t2-cancelled");
}

#[test]
fn closed_destination_releases_idle_stream() {
    let (mut s, _) = session();
    s.eval(
        "(def p (suss.async/stream-pair 1))
            (def c (a/chan 1))
            (def pump (a/stream-reader->chan (first p) c))",
    )
    .unwrap();
    drain(&mut s);
    s.eval("(a/close! c)").unwrap();
    drain(&mut s);
    assert_eq!(s.pending_stream_operation_count().unwrap(), 0);
    assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
    assert_true(&mut s, "(not= 0 (suss.internal.async/status pump))");
}

#[test]
fn stream_failure_cannot_look_like_eof() {
    let (mut s, _) = session();
    s.eval(
        "(def p (suss.async/stream-pair 1))
            (def c (a/chan 1))
            (def pump (a/stream-reader->chan (first p) c))
            (suss.async/fail! (second p) :broken)",
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= 2 (suss.internal.async/status pump))
                             (= :broken (suss.internal.async/result pump)))",
    );
}

#[test]
fn committed_take_cannot_be_cancelled() {
    let (mut s, _) = session();
    s.eval(
        "(def ch (a/chan))
            (def take-op (a/chan->future ch))
            (def accepted (a/offer! ch 42))
            (def cancelled (suss.async/cancel! take-op))",
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(and accepted (not cancelled)
                             (= 1 (suss.internal.async/status take-op))
                             (= 42 (suss.internal.async/result take-op)))",
    );
}

#[test]
fn nil_and_failed_writes_never_report_success_or_consume_invalid_batches() {
    let (mut s, _) = session();
    s.eval(
        r#"
        (def input (suss.async/stream-pair 3))
        (def dest (a/chan 3))
        (def reader (a/stream-reader->chan (first input) dest 3))
        (suss.async/write-chunk (second input) [1 nil 2])
        (def output (suss.async/stream-pair 1))
        (def source (a/chan 2))
        (a/offer! source :a)
        (a/offer! source :b)
        (def rejected (try (a/chan->stream-writer source (second output) 2)
                           false (catch :default _ true)))
        (def queued [(a/poll! source) (a/poll! source)])
        (suss.async/close! (first output))
        (def writer (a/chan->stream-writer source (second output)))
        (a/offer! source :late)
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= 2 (suss.internal.async/status reader))
        (= 1 (a/poll! dest)) (a/closed? dest)
        (= 1 (:index (ex-data (suss.internal.async/result reader)))))",
    );
    assert_true(
        &mut s,
        "(and rejected (= [:a :b] queued)
        (= 2 (suss.internal.async/status writer)) (a/closed? source))",
    );
}

#[test]
fn close_or_cancel_releases_backpressured_pump_and_does_not_leave_a_pending_put() {
    let (mut s, _) = session();
    for stop in ["(a/close! dst)", "(suss.async/cancel! pump)"] {
        s.eval(
            "(def pair (suss.async/stream-pair 2))
                (def dst (a/chan 1))
                (def pump (a/stream-reader->chan (first pair) dst))
                (suss.async/write-chunk (second pair) [11 22])",
        )
        .unwrap();
        drain(&mut s);
        assert_true(&mut s, "(= 0 (suss.internal.async/status pump))");
        s.eval(stop).unwrap();
        drain(&mut s);
        s.collect().unwrap();
        assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
        assert_eq!(s.pending_stream_operation_count().unwrap(), 0);
        assert_true(
            &mut s,
            "(and (not= 0 (suss.internal.async/status pump))
            (a/closed? dst) (= [11 nil] [(a/poll! dst) (a/poll! dst)]))",
        );
    }
}

#[test]
fn cancelling_before_first_turn_leaves_stream_endpoints_with_caller() {
    let (mut s, _) = session();
    s.eval(
        "(def pair (suss.async/stream-pair 1))
         (def src (a/chan))
         (def dst (a/chan))
         (def reader (a/stream-reader->chan (first pair) dst))
         (def writer (a/chan->stream-writer src (second pair)))
         (suss.async/cancel! reader)
         (suss.async/cancel! writer)",
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= 3 (suss.internal.async/status reader))
        (= 3 (suss.internal.async/status writer))
        (not (a/closed? src)) (not (a/closed? dst)))",
    );
    s.eval(
        "(def sent (suss.async/write-chunk (second pair) [42]))
            (def received (suss.async/read-chunk (first pair) 1))",
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= 1 (suss.internal.async/status sent))
        (= [42] (suss.internal.async/result received)))",
    );
    s.eval("(suss.async/close! (first pair)) (suss.async/close! (second pair))")
        .unwrap();
    assert_eq!(s.pending_stream_operation_count().unwrap(), 0);
    assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
}
