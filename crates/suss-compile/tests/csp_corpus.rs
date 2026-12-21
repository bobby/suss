//! Execution regressions for M9-04 (#39): adapted core.async compatibility
//! corpus covering published combinators, fan-in/fan-out, and stress/GC cleanup.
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
            "(ns csp-corpus-test
               (:require [suss.core.async :as a])
               (:require-macros [suss.core.async :as a :refer [go go-loop <! >! alts! alt!]]))",
            &mut macros,
        )
        .unwrap();
    (session, macros)
}

fn drain(session: &mut Session) {
    let mut turns = 0;
    while session.run_async_turn().unwrap() {
        turns += 1;
        assert!(turns < 40_000, "async scheduler did not quiesce");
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
fn combinators_onto_to_pipe_reduce_into_merge_split_map() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        ;; to-chan! + into
        (def into-ch (a/into [] (a/to-chan! [1 2 3 4])))

        ;; onto-chan! with close? false keeps destination open
        (def onto-dst (a/chan 4))
        (def onto-done (a/onto-chan! onto-dst [:a :b] false))

        ;; pipe copies and closes destination
        (def piped-dst (a/chan 4))
        (a/pipe (a/to-chan! [10 20 30]) piped-dst)
        (def piped-res (a/into [] piped-dst))

        ;; reduce honors reduced? early termination
        (def red-res
          (a/reduce (fn [acc x]
                      (if (>= acc 6)
                        (reduced acc)
                        (+ acc x)))
                    0
                    (a/to-chan! [1 2 3 4 5])))

        ;; merge combines multiple source channels and closes when all finish
        (def merged-res
          (a/into #{} (a/merge [(a/to-chan! [1 2]) (a/to-chan! [3 4])])))

        ;; split routes by predicate
        (def split-pair (a/split even? (a/to-chan! [1 2 3 4 5 6]) 4 4))
        (def evens-res (a/into [] (first split-pair)))
        (def odds-res (a/into [] (second split-pair)))

        ;; map zips values across source channels and closes on shortest
        (def mapped-res
          (a/into [] (a/map + [(a/to-chan! [1 2 3]) (a/to-chan! [10 20])])))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);

    assert_true(&mut s, "(= (a/poll! into-ch) [1 2 3 4])");
    assert_true(&mut s, "(a/closed? onto-done)");
    assert_true(&mut s, "(not (a/closed? onto-dst))");
    assert_true(
        &mut s,
        "(= [(a/poll! onto-dst) (a/poll! onto-dst)] [:a :b])",
    );
    assert_true(&mut s, "(= (a/poll! piped-res) [10 20 30])");
    assert_true(&mut s, "(a/closed? piped-dst)");
    assert_true(&mut s, "(= (a/poll! red-res) 6)");
    assert_true(&mut s, "(= (a/poll! merged-res) #{1 2 3 4})");
    assert_true(&mut s, "(= (a/poll! evens-res) [2 4 6])");
    assert_true(&mut s, "(= (a/poll! odds-res) [1 3 5])");
    assert_true(&mut s, "(= (a/poll! mapped-res) [11 22])");
}

#[test]
fn fanout_and_fanin_mult_pub_and_mix() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        ;; mult fans out to multiple taps and respects close? flag
        (def m-src (a/chan 4))
        (def m (a/mult m-src))
        (def t1 (a/chan 4))
        (def t2 (a/chan 4))
        (a/tap m t1 true)
        (a/tap m t2 false)
        (a/onto-chan! m-src [:x :y] true)

        ;; pub routes by topic-fn
        (def p-src (a/chan 4))
        (def p (a/pub p-src :topic))
        (def news-ch (a/chan 4))
        (def sports-ch (a/chan 4))
        (a/sub p :news news-ch)
        (a/sub p :sports sports-ch)
        (a/onto-chan! p-src
                      [{:topic :news :v 1}
                       {:topic :sports :v 2}
                       {:topic :other :v 3}
                       {:topic :news :v 4}]
                      true)
        (def news-res (a/into [] news-ch))
        (def sports-res (a/into [] sports-ch))

        ;; pub unsub-all closes internal topic mult channels cleanly
        (def p2-src (a/chan 2))
        (def p2 (a/pub p2-src :topic))
        (def p2-sub (a/chan 2))
        (a/sub p2 :a p2-sub)
        (a/unsub-all p2 :a)
        (a/unsub-all p2)
        (a/close! p2-src)

        ;; mix with solo and mute
        (def mix-out (a/chan 8))
        (def mx (a/mix mix-out))
        (def mi1 (a/chan 4))
        (def mi2 (a/chan 4))
        (a/admix mx mi1)
        (a/admix mx mi2)
        (a/toggle mx {mi1 {:mute true}})
        (a/onto-chan! mi1 [:dropped-1 :dropped-2] true)
        (a/onto-chan! mi2 [:kept-1 :kept-2] true)
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);

    assert_true(&mut s, "(= [(a/poll! t1) (a/poll! t1)] [:x :y])");
    assert_true(&mut s, "(a/closed? t1)");
    assert_true(&mut s, "(= [(a/poll! t2) (a/poll! t2)] [:x :y])");
    assert_true(&mut s, "(not (a/closed? t2))");

    assert_true(
        &mut s,
        "(= (a/poll! news-res) [{:topic :news :v 1} {:topic :news :v 4}])",
    );
    assert_true(&mut s, "(= (a/poll! sports-res) [{:topic :sports :v 2}])");
    assert_true(
        &mut s,
        "(= [(a/poll! mix-out) (a/poll! mix-out) (a/poll! mix-out)] [:kept-1 :kept-2 nil])",
    );
}

#[test]
fn stress_ping_pong_and_gc_cleanup_across_many_iterations() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        (def a-ch (a/chan))
        (def b-ch (a/chan))
        (def rounds 100)

        (def worker
          (go-loop []
            (let [v (<! a-ch)]
              (if (nil? v)
                :worker-done
                (do
                  (>! b-ch (+ v 1))
                  (recur))))))

        (def driver
          (go-loop [i 0 acc 0]
            (if (< i rounds)
              (do
                (>! a-ch i)
                (let [reply (<! b-ch)]
                  (recur (+ i 1) (+ acc reply))))
              (do
                (a/close! a-ch)
                acc))))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    s.collect().unwrap();
    // Check scheduler roots as well as the observable result. A blocked
    // continuation can survive collection even when no ready work remains.
    assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
    assert_eq!(s.async_retiring_count().unwrap(), 0);

    // sum_{i=0..99} (i + 1) = 100 * 101 / 2 = 5050
    assert_true(&mut s, "(= (a/poll! driver) 5050)");
    assert_true(&mut s, "(= (a/poll! worker) :worker-done)");
}

#[test]
fn map_allows_a_producer_to_write_inputs_in_reverse_order() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        "(def x (a/chan)) (def y (a/chan))
                        (def out (a/map + [x y] 1))
                        (go (>! y 2) (>! x 1))",
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= 3 (a/poll! out))");
}

#[test]
fn solo_overrides_mute() {
    let (mut s, _) = session();
    s.eval(
        "(def c (a/chan 1)) (def out (a/chan 1)) (def mx (a/mix out))
            (a/admix mx c) (a/toggle mx {c {:solo true :mute true}})",
    )
    .unwrap();
    drain(&mut s);
    s.eval("(a/put! c 5)").unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= 5 (a/poll! out))");
}

#[test]
fn to_chan_does_not_force_entire_lazy_input() {
    let (mut s, _) = session();
    s.eval(
        "(def seen (atom 0))
            (def out (a/to-chan! (map (fn [x] (swap! seen inc) x) (range 1000))))",
    )
    .unwrap();
    assert_true(&mut s, "(< @seen 1000)");
}

#[test]
fn map_retires_partial_registration_on_queue_overflow() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        "(def x (a/chan))
         (def y (a/chan))
         (dotimes [_ 1024] (a/take! y (fn [_] nil)))
         (def out (a/map + [x y]))",
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(and (a/closed? out) (nil? (a/offer! x 42)))");
}

#[test]
fn cancelled_combinators_retire_takes_puts_and_selections() {
    let (mut s, _) = session();
    s.eval(
        "(def src (a/chan))
         (def dst (a/chan))
         (a/pipe src dst)
         (def full (a/chan))
         (a/onto-chan! full [:lost])
         (def x (a/chan))
         (def y (a/chan))
         (def merged (a/merge [x y]))",
    )
    .unwrap();
    drain(&mut s);
    assert_eq!(s.request_cancel_pending_tasks().unwrap(), 3);
    drain(&mut s);
    assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
    assert_true(
        &mut s,
        "(and (every? a/closed? [dst full merged])
        (nil? (a/offer! src :lost)) (nil? (a/poll! full))
        (nil? (a/offer! x 1)) (nil? (a/offer! y 2)))",
    );
}
