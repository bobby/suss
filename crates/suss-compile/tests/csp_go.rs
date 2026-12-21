//! Execution regressions for M9-02 (#37): go / go-loop state machines over
//! Suss's continuation lowering (lexical locals, loops, nested bindings,
//! exceptions, parking ops, alt!/alts!, and unsupported-context diagnostics).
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
            "(ns csp-go-test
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
fn go_lexical_locals_loops_and_rendezvous() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        (def ch (a/chan))
        (def producer
          (go-loop [i 1]
            (if (<= i 5)
              (do
                (>! ch (* i 10))
                (recur (inc i)))
              (do
                (a/close! ch)
                :produced))))
        (def consumer
          (go
            (let [prefix :sum]
              (loop [acc 0]
                (let [v (<! ch)]
                  (if (nil? v)
                    [prefix acc]
                    (recur (+ acc v))))))))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= (a/poll! producer) :produced)");
    assert_true(&mut s, "(= (a/poll! consumer) [:sum 150])");
    assert_true(&mut s, "(and (a/closed? producer) (a/closed? consumer))");
}

#[test]
fn go_preserves_dynamic_bindings_and_try_catch_finally_across_parks() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        (def ^:dynamic *ctx* :root)
        (def bc1 (a/chan))
        (def bc2 (a/chan))
        (def ec1 (a/chan))
        (def uc1 (a/chan))
        (def cleanup-ran (atom false))

        (def bound-go
          (go
            (binding [*ctx* :outer]
              (let [a *ctx*
                    x (<! bc1)
                    b (binding [*ctx* :inner]
                        (let [y (<! bc2)]
                          [*ctx* y]))
                    c *ctx*]
                [a x b c]))))

        (def exc-go
          (go
            (try
              (let [v (<! ec1)]
                (when (= v :boom)
                  (throw (ex-info "exploded" {:v v})))
                :no-throw)
              (catch Exception e
                [:caught (ex-message e) (:v (ex-data e))])
              (finally
                (reset! cleanup-ran true)))))

        (def uncaught-ch
          (go
            (<! uc1)
            (throw (ex-info "uncaught" {}))))

        (a/put! bc1 :first)
        (a/put! bc2 :second)
        (a/put! ec1 :boom)
        (a/put! uc1 :trigger-uncaught)
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(
        &mut s,
        "(= (a/poll! bound-go) [:outer :first [:inner :second] :outer])",
    );
    assert_true(&mut s, "@cleanup-ran");
    assert_true(&mut s, "(= (a/poll! exc-go) [:caught \"exploded\" :boom])");
    // Uncaught exception still closes the go return channel cleanly.
    assert_true(
        &mut s,
        "(and (a/closed? uncaught-ch) (nil? (a/poll! uncaught-ch)))",
    );
}

#[test]
fn go_alts_and_alt_macros_support_take_put_priority_and_default() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        r#"
        (def a-ch (a/chan 1))
        (def b-ch (a/chan 1))
        (def out-ch (a/chan 1))
        (a/offer! a-ch :from-a)
        (a/offer! b-ch :from-b)

        (def r1
          (go
            (alts! [a-ch b-ch] :priority true)))

        (def r2
          (go
            (alt!
              b-ch ([v p] [:took v (identical? p b-ch)])
              :default :missed)))

        (def empty-ch (a/chan))
        (def r3
          (go
            (alt!
              empty-ch ([v] [:unexpected v])
              :default :hit-default)))

        (def r4
          (go
            (alt!
              [[out-ch :sent-via-alt]] ([ok] [:put-ok ok])
              :priority true)))

        ;; alt! destructuring and strict left-to-right put-clause evaluation order
        (def pair-ch (a/chan 1))
        (a/offer! pair-ch [10 20])
        (def r5
          (go
            (alt!
              pair-ch ([[x y]] (+ x y)))))

        (def eval-log (atom []))
        (def rec (fn [tag val] (swap! eval-log conj tag) val))
        (def p-order-1 (a/chan 1))
        (def p-order-2 (a/chan))
        (def r6
          (go
            (alt!
              [[(rec :p1 p-order-1) (rec :v1 :payload)]] ([ok] ok)
              (rec :p2 p-order-2) ([v] v)
              :priority true)))
        "#,
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= (a/poll! r1) [:from-a a-ch])");
    assert_true(&mut s, "(= (a/poll! r2) [:took :from-b true])");
    assert_true(&mut s, "(= (a/poll! r3) :hit-default)");
    assert_true(&mut s, "(= (a/poll! r4) [:put-ok true])");
    assert_true(&mut s, "(= (a/poll! out-ch) :sent-via-alt)");
    assert_true(&mut s, "(= (a/poll! r5) 30)");
    assert_true(&mut s, "(= (a/poll! r6) true)");
    assert_true(&mut s, "(= @eval-log [:p1 :v1 :p2])");

    // Odd number of forms to alt! must diagnose at macroexpansion time.
    assert!(s.eval_with_macros("(go (alt! a-ch))", &mut macros).is_err());
}

#[test]
fn parking_operations_outside_go_or_across_nested_fn_diagnose() {
    let (mut s, mut macros) = session();
    s.eval_with_macros("(def c (a/chan 1))", &mut macros)
        .unwrap();
    for bad in [
        "(<! c)",
        "(>! c 1)",
        "(alts! [c])",
        "(alt! c ([v] v))",
        "(go ((fn [] (<! c))))",
        "(go (future (<! c)))",
        "(future (>! c 1))",
        "(future (alts! [c]))",
        "(future (alt! c ([v] v)))",
    ] {
        let res = s.eval_with_macros(bad, &mut macros);
        assert!(
            res.is_err(),
            "expected compile diagnostic for unsupported parking context: {bad}"
        );
    }
}

#[test]
fn go_result_is_consumed_once() {
    let (mut s, mut macros) = session();
    s.eval_with_macros("(def ret (go 42))", &mut macros)
        .unwrap();
    drain(&mut s);
    assert_true(&mut s, "(= [42 nil] [(a/poll! ret) (a/poll! ret)])");
}

#[test]
fn future_is_not_a_go_context() {
    let (mut s, mut macros) = session();
    assert!(
        s.eval_with_macros("(future (<! (a/chan)))", &mut macros)
            .is_err()
    );
}

#[test]
fn cancelled_go_retires_all_parking_operations() {
    let (mut s, mut macros) = session();
    s.eval_with_macros(
        "(def x (a/chan)) (def y (a/chan)) (def z (a/chan)) (def w (a/chan))
         (def consumer (go (<! x)))
         (def producer (go (>! y :ghost)))
         (def selector (go (alts! [z [w :ghost]])))",
        &mut macros,
    )
    .unwrap();
    drain(&mut s);
    assert_eq!(s.request_cancel_pending_tasks().unwrap(), 3);
    drain(&mut s);
    assert_eq!(s.async_task_counts().unwrap(), (0, 0, 0));
    assert_true(
        &mut s,
        "(and (every? a/closed? [producer consumer selector])
        (nil? (a/offer! x 1)) (nil? (a/poll! y))
        (nil? (a/offer! z 2)) (nil? (a/poll! w)))",
    );
}
