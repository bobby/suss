//! Execution regressions for M9-01 (#36): CSP channels, buffers, selection,
//! cancellation, and bounded queue/resource invariants.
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
            "(ns csp-test
               (:require [suss.async]
                         [suss.core.async :as a])
               (:require-macros [suss.async :refer [future await]]))",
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

fn eval_ok(session: &mut Session, source: &str) {
    if let Err(err) = session.eval(source) {
        panic!("Eval error for `{source}`: {err:?}");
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
fn unbuffered_rendezvous_close_and_nil_rejection() {
    let (mut s, _) = session();
    eval_ok(
        &mut s,
        r#"
        (def log (atom []))
        (def c (a/chan))
        ;; nil put must throw
        (def nil-rejected (try (a/put! c nil) false (catch :default _ true)))
        ;; Put parks until take arrives
        (a/put! c :hello #(swap! log conj [:put %]))
        (a/take! c #(swap! log conj [:take %]))
        ;; Take parks until put arrives
        (a/take! c #(swap! log conj [:take2 %]))
        (a/put! c :world #(swap! log conj [:put2 %]))
        "#,
    );
    drain(&mut s);
    assert_true(&mut s, "nil-rejected");
    assert_true(
        &mut s,
        "(= @log [[:take :hello] [:put2 true] [:put true] [:take2 :world]])",
    );

    // Closing wakes parked takers and rejects new puts. Already queued puts drain.
    s.eval(
        r#"
        (def close-log (atom []))
        (def c2 (a/chan))
        (a/take! c2 #(swap! close-log conj [:t1 %]))
        (a/take! c2 #(swap! close-log conj [:t2 %]))
        (a/close! c2)
        (def closed-flag (a/closed? c2))
        (a/put! c2 :late #(swap! close-log conj [:late %]))
        (def c3 (a/chan))
        (a/put! c3 :parked #(swap! close-log conj [:p1 %]))
        (a/close! c3)
        (def queued (a/poll! c3))
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(and closed-flag (= :parked queued))");
    assert_true(
        &mut s,
        "(= (set @close-log) #{[:t1 nil] [:t2 nil] [:late false] [:p1 true]})",
    );
}

#[test]
fn fixed_dropping_sliding_and_promise_buffers() {
    let (mut s, _) = session();
    // Fixed buffer: parks past capacity, drains FIFO, delivers remaining buffered items after close.
    s.eval(
        r#"
        (def fc (a/chan 2))
        (def f-log (atom []))
        (a/put! fc 1 #(swap! f-log conj [:p1 %]))
        (a/put! fc 2 #(swap! f-log conj [:p2 %]))
        (a/put! fc 3 #(swap! f-log conj [:p3 %]))
        (def before-take @f-log)
        (def v1 (a/poll! fc))
        "#,
    )
    .unwrap();
    drain(&mut s);
    s.eval(
        r#"
        (a/close! fc)
        (def v2 (a/poll! fc))
        (def v3 (a/poll! fc))
        (def v4 (a/poll! fc))
        (def late-offer (a/offer! fc 99))
        "#,
    )
    .unwrap();
    assert_true(&mut s, "(= before-take [[:p1 true] [:p2 true]])");
    assert_true(&mut s, "(= @f-log [[:p1 true] [:p2 true] [:p3 true]])");
    assert_true(&mut s, "(= [v1 v2 v3 v4 late-offer] [1 2 3 nil false])");

    // Dropping buffer: keeps first n, drops newest, never blocks.
    s.eval(
        r#"
        (def db (a/dropping-buffer 2))
        (def db-unblocking (a/unblocking-buffer? db))
        (def dc (a/chan db))
        (a/put! dc :a)
        (a/put! dc :b)
        (a/put! dc :c)
        (def d-vals [(a/poll! dc) (a/poll! dc) (a/poll! dc)])
        "#,
    )
    .unwrap();
    assert_true(&mut s, "db-unblocking");
    assert_true(&mut s, "(= d-vals [:a :b nil])");

    // Sliding buffer: keeps newest n, drops oldest, never blocks.
    s.eval(
        r#"
        (def sb (a/sliding-buffer 2))
        (def sb-unblocking (a/unblocking-buffer? sb))
        (def sc (a/chan sb))
        (a/put! sc :a)
        (a/put! sc :b)
        (a/put! sc :c)
        (def s-vals [(a/poll! sc) (a/poll! sc) (a/poll! sc)])
        "#,
    )
    .unwrap();
    assert_true(&mut s, "sb-unblocking");
    assert_true(&mut s, "(= s-vals [:b :c nil])");

    // Promise channel: delivers first value forever; closing empty delivers nil.
    s.eval(
        r#"
        (def pc (a/promise-chan))
        (def p-res (atom []))
        (a/take! pc #(swap! p-res conj %))
        (a/put! pc :once)
        (a/put! pc :ignored)
        (a/take! pc #(swap! p-res conj %))
        (def pc-empty (a/promise-chan))
        (a/take! pc-empty #(swap! p-res conj [:empty %]))
        (a/close! pc-empty)
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= @p-res [:once :once [:empty nil]])");
    assert_true(&mut s, "(= (a/poll! pc) :once)");
}

#[test]
fn transducers_and_exception_handler_on_buffered_channels() {
    let (mut s, _) = session();
    s.eval(
        r#"
        (def no-buf-err (try (a/chan nil (map inc)) false (catch :default _ true)))
        ;; Transducer with reduced (take 2) closes channel automatically.
        (def tc (a/chan 4 (comp (filter even?) (map #(* % 10)) (take 2))))
        (a/offer! tc 1)
        (a/offer! tc 2)
        (a/offer! tc 3)
        (a/offer! tc 4)
        (def tc-closed (a/closed? tc))
        (def tc-vals [(a/poll! tc) (a/poll! tc) (a/poll! tc)])

        ;; Exception handler turns thrown errors into values on the channel.
        (def ec (a/chan 2 (map (fn [x] (if (= x :boom) (throw (ex-info "kaboom" {})) x)))
                  (fn [_] :recovered)))
        (a/offer! ec :ok)
        (a/offer! ec :boom)
        (def ec-vals [(a/poll! ec) (a/poll! ec)])

        ;; Buffered channel with parked puts + close! must still apply transducer and
        ;; run deferred 1-arg completion once parked puts finish draining.
        (def pc-xf (a/chan 1 (partition-all 2)))
        (a/put! pc-xf 1)
        (a/put! pc-xf 2)
        (a/put! pc-xf 3)
        (a/close! pc-xf)
        (def pc-xf-vals [(a/poll! pc-xf) (a/poll! pc-xf) (a/poll! pc-xf)])

        ;; Buffered channel with (take 2) and >2 puts must reject excess parked puts
        ;; with false and never deliver them raw.
        (def tk-ch (a/chan 1 (take 2)))
        (def tk-put-res (atom []))
        (a/put! tk-ch :a #(swap! tk-put-res conj [:a %]))
        (a/put! tk-ch :b #(swap! tk-put-res conj [:b %]))
        (a/put! tk-ch :c #(swap! tk-put-res conj [:c %]))
        (def tk-vals [(a/poll! tk-ch) (a/poll! tk-ch) (a/poll! tk-ch)])
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "no-buf-err");
    assert_true(&mut s, "tc-closed");
    assert_true(&mut s, "(= tc-vals [20 40 nil])");
    assert_true(&mut s, "(= ec-vals [:ok :recovered])");
    assert_true(&mut s, "(= pc-xf-vals [[1 2] [3] nil])");
    assert_true(&mut s, "(= tk-vals [:a :b nil])");
    assert_true(&mut s, "(= @tk-put-res [[:a true] [:b true] [:c false]])");
}

#[test]
fn selection_priority_default_fairness_and_single_winner() {
    let (mut s, mut macros) = session();
    // Priority & default
    s.eval(
        r#"
        (def a-ch (a/chan 2))
        (def b-ch (a/chan 2))
        (def prio-res (atom nil))
        (a/offer! a-ch :from-a)
        (a/offer! b-ch :from-b)
        (reset! prio-res @(a/do-alts (fn [_] (reset! prio-res :unexpected)) [a-ch b-ch] {:priority true}))
        (def empty-a (a/chan))
        (def empty-b (a/chan))
        (def def-res (atom nil))
        (reset! def-res @(a/do-alts (fn [_] (reset! def-res :unexpected)) [empty-a empty-b] {:default :none}))
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= @prio-res [:from-a a-ch])");
    assert_true(&mut s, "(= @def-res [:none :default])");

    // Parked single-winner: winning on p1 must deactivate p2 so p2 doesn't swallow a later put.
    s.eval(
        r#"
        (def p1 (a/chan))
        (def p2 (a/chan))
        (def won (atom []))
        (a/do-alts #(swap! won conj %) [p1 p2] {})
        (a/put! p1 :v1)
        (a/put! p2 :v2)
        "#,
    )
    .unwrap();
    drain(&mut s);
    s.eval("(def p2-val (a/poll! p2))").unwrap();
    assert_true(&mut s, "(= @won [[:v1 p1]])");
    assert_true(&mut s, "(= p2-val :v2)");

    // Fairness across 200 selections on two always-ready channels.
    s.eval_with_macros(
        r#"
        (def f1 (a/chan (a/sliding-buffer 1)))
        (def f2 (a/chan (a/sliding-buffer 1)))
        (def counts (atom [0 0]))
        (dotimes [_ 200]
          (a/offer! f1 :one)
          (a/offer! f2 :two)
          (let [[v _] @(a/do-alts (fn [_] nil) [f1 f2] {})]
            (swap! counts update (if (= v :one) 0 1) inc)))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(let [[c1 c2] @counts] (and (= (+ c1 c2) 200) (>= c1 60) (>= c2 60)))",
    );
}

#[test]
fn cancellation_and_bounded_queue_cleanup() {
    let (mut s, mut macros) = session();
    // Cancelling parked take/put/alts completions leaves channels clean without swallowing values.
    s.eval(
        r#"
        (def c (a/chan))
        (def t-comp (a/take-completion! c))
        (def cancelled-t (suss.async/cancel! t-comp))
        (a/put! c :preserved)
        (def got-after-cancel (a/poll! c))

        (def p-comp (a/put-completion! c :ghost))
        (def cancelled-p (suss.async/cancel! p-comp))
        (def poll-empty (a/poll! c))

        (def x1 (a/chan))
        (def x2 (a/chan))
        (def alt-comp (a/alts-completion! [x1 x2]))
        (def cancelled-alt (suss.async/cancel! alt-comp))
        (a/put! x1 :alive1)
        (a/put! x2 :alive2)
        (def alive-vals [(a/poll! x1) (a/poll! x2)])
        "#,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "cancelled-t");
    assert_true(&mut s, "(= got-after-cancel :preserved)");
    assert_true(&mut s, "cancelled-p");
    assert_true(&mut s, "(nil? poll-empty)");
    assert_true(&mut s, "cancelled-alt");
    assert_true(&mut s, "(= alive-vals [:alive1 :alive2])");

    // Bounded resources: >1024 active puts throws, while 1500 polls/cancelled takes reclaim cleanly.
    s.eval_with_macros(
        r#"
        (def q (a/chan))
        (dotimes [_ 1500]
          (a/poll! q))
        (dotimes [_ 1500]
          (let [tc (a/take-completion! q)]
            (suss.async/cancel! tc)))
        (a/put! q :still-works)
        (def after-cleanup (a/poll! q))

        (def bounded (a/chan))
        (def overflow-caught
          (try
            (dotimes [i 1025]
              (a/put! bounded i))
            false
            (catch :default e
              (some? (re-find #"1024" (ex-message e))))))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= after-cleanup :still-works)");
    assert_true(&mut s, "overflow-caught");
}

#[test]
fn close_does_not_drop_parked_put() {
    let (mut s, _) = session();
    eval_ok(&mut s, "(def c (a/chan)) (a/put! c :one) (a/close! c)");
    drain(&mut s);
    assert_true(&mut s, "(= [:one nil] [(a/poll! c) (a/poll! c)])");
}

#[test]
fn put_reports_acceptance() {
    let (mut s, _) = session();
    assert_true(
        &mut s,
        "(let [c (a/chan 1)]
                           (= [true nil false] [(a/put! c 1) (a/close! c) (a/put! c 2)]))",
    );
}

#[test]
fn bad_alternative_leaves_no_registered_take() {
    let (mut s, _) = session();
    eval_ok(
        &mut s,
        "(def x (a/chan)) (def y (a/chan))
                     (def caught (try (a/alts-completion! [x [y nil]] {:priority true})
                                      false (catch :default _ true)))",
    );
    assert_true(&mut s, "(and caught (not (a/offer! x :later)))");
}

#[test]
fn nonblocking_offer_does_not_need_a_queue_slot() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        "(def q (a/chan)) (dotimes [i 1024] (a/put! q i))",
        &mut macros,
    )
    .unwrap();
    assert_true(
        &mut s,
        "(try (not (a/offer! q :extra)) (catch :default _ false))",
    );
}

#[test]
fn selection_validates_all_arms_and_retires_pending_callbacks() {
    let (mut s, _) = session();
    eval_ok(
        &mut s,
        r#"
        (def c (a/chan))
        (def full (a/chan 1))
        (a/put! full :original)
        (def seen (atom []))
        (def callback (fn [v] (swap! seen conj v)))
        (def bad (fn [ops] (try (a/do-alts callback ops {:priority true})
                                false (catch :default _ true))))
        (def invalid [(bad [c [c :same]]) (bad [full [c nil]]) (bad [full 1]) (bad [full [1 2]]) (bad []) (bad [c [full nil]])])
        (def orphan? (a/offer! c :lost))
        (def result (a/do-alts callback [full] {}))
        (def fallback (a/do-alts callback [c] {:default false}))
    "#,
    );
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (every? true? invalid) (not orphan?) (empty? @seen)
        (= @result [:original full]) (= @fallback [false :default]))",
    );
    eval_ok(
        &mut s,
        "(def put-op (a/put-completion! c 13))
                     (def taken (a/poll! c))
                     (def cancelled (suss.async/cancel! put-op))
                     (def alt-op (a/alts-completion! [c full]))
                     (a/offer! c 14)
                     (def cancelled-alt (suss.async/cancel! alt-op))",
    );
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= taken 13) (not cancelled) (not cancelled-alt)
        (= true (suss.internal.async/result put-op))
        (= [14 c] (suss.internal.async/result alt-op)))",
    );
}

// Behavioral cases adapted from clojure/core.async v1.9.865, EPL-1.0.
// See docs/runtime/csp.md for the pinned revision and test mapping.
#[test]
fn pinned_nonblocking_operations_and_expanding_transducer() {
    let (mut s, _) = session();
    assert_true(
        &mut s,
        "(let [c (a/chan 2)]
      (= [true true nil 1 2 nil] [(a/offer! c 1) (a/offer! c 2) (a/offer! c 3)
                                  (a/poll! c) (a/poll! c) (a/poll! c)]))",
    );
    assert_true(
        &mut s,
        "(let [c (a/chan 1 (mapcat identity))]
       (= [true 1 nil 2 3 true] [(a/put! c [1 2 3]) (a/poll! c) (a/offer! c [4 5 6])
                                  (a/poll! c) (a/poll! c) (a/offer! c [4 5 6])]))",
    );
}

#[test]
fn immediate_callbacks_honor_on_caller_and_parked_callbacks_always_defer() {
    let (mut s, _) = session();
    eval_ok(
        &mut s,
        r#"
        (def c (a/chan 1))
        (def events (atom []))
        (def cb (fn [v] (swap! events conj v)))
        (a/put! c 1 cb true)
        (a/take! c cb false)
        (a/take! c cb true)
        (a/put! c 2)
        (def immediate @events)
    "#,
    );
    drain(&mut s);
    assert_true(&mut s, "(and (= [true] immediate) (= [true 1 2] @events))");
}

#[test]
fn buffered_refill_commits_before_calling_a_reentrant_transducer() {
    let (mut s, _) = session();
    eval_ok(
        &mut s,
        r#"
        (def parked (atom nil))
        (def cancelled (atom nil))
        (def ch (a/chan 1 (map (fn [v]
                                 (when (= 2 v)
                                   (reset! cancelled (suss.async/cancel! @parked)))
                                 v))))
        (a/offer! ch 1)
        (reset! parked (a/put-completion! ch 2))
        (def observed [(a/poll! ch) (a/poll! ch)])
    "#,
    );
    drain(&mut s);
    assert_true(
        &mut s,
        "(and (= [1 2] observed) (false? @cancelled)
        (= 1 (suss.internal.async/status @parked)))",
    );
}
