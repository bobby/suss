//! Invalid repeat counts follow Clojure: non-number counts throw (#286).
use suss_cli::portable_session::Session;

#[test]
fn repeat_rejects_nominal_counts_without_running_conversion_hooks() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        for source in [
            // Clojure governs (#286): test-repeat's :default branch throws for a
            // non-number count, where pinned ClojureScript converts it to NaN.
            "(try (repeat :a :a) false (catch :default e true))",
            "(try (repeat 'not-a-count 7) false (catch :default e true))",
            "(try (repeat [1] 7) false (catch :default e true))",
            "(try (repeat nil nil) false (catch :default e true))",
            // A nominal value has no inherited JavaScript conversion method.
            "(do (deftype RepeatInheritedValue []) (try (.valueOf (RepeatInheritedValue.)) false (catch :default e true)))",
            // Object counts are rejected without running conversion hooks.
            "(do (def repeat-coercion-trace []) (deftype RepeatStringCount [] Object (toString [this] (set! repeat-coercion-trace (conj repeat-coercion-trace :string)) \"not-a-count\")) (and (try (repeat (RepeatStringCount.) 7) false (catch :default e true)) (= repeat-coercion-trace [])))",
            "(do (set! repeat-coercion-trace []) (deftype RepeatNumberCount [] Object (valueOf [this] (set! repeat-coercion-trace (conj repeat-coercion-trace :number)) 0) (toString [this] (throw 99))) (and (try (repeat (RepeatNumberCount.) 7) false (catch :default e (not= e 99))) (= repeat-coercion-trace [])))",
            // Numeric counts, including non-positive ones.
            "(= [7 7] (repeat 2 7))",
            "(= [] (repeat 0 7) (repeat -1 7) (repeat ##NaN 7))",
        ] {
            let value = session.eval(source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
            session.collect().unwrap();
            session.inspect(&value, |mut store, value| {
                assert_eq!(suss_cli::portable_session::sentinel_tag(&mut store, &value)?.expect("Boolean ABI"), 4, "{source}");
                Ok(())
            }).unwrap();
        }
    }
}
