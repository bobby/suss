//! Check the public comparator and type functions from the shipped core in both stores.
use suss_compile::portable_session::gc::*;
use suss_compile::portable_session::sentinel_tag;
use suss_cli::portable_session::{Session, SessionError, SessionOptions, SessionValue};
use suss_compile::portable::resolve::Phase;

fn boolean(session: &mut Session, source: &str, expected: bool) {
    let value = session.eval(source).unwrap();
    session.collect().unwrap();
    let actual = session
        .inspect(&value, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(actual, if expected { 4 } else { 2 }, "{source}");
}
fn number(session: &mut Session, value: &SessionValue, expected: f64) {
    session.collect().unwrap();
    let actual = session
        .inspect(value, |store, value| {
            suss_compile::portable_session::runtime_number(store, &value)
        })
        .unwrap()
        .expect("number");
    // Integral expectations are Clojure longs, others doubles.
    let integral = expected.is_finite()
        && expected.fract() == 0.0
        && !(expected == 0.0 && expected.is_sign_negative());
    let expected = if integral {
        suss_compile::portable_session::RuntimeNumber::Long(expected as i64)
    } else {
        suss_compile::portable_session::RuntimeNumber::Double(expected)
    };
    assert_eq!(actual, expected);
}

fn expect_language_error(
    session: &mut Session,
    error: SessionError,
    expected_descriptor: i64,
    expected_message: &str,
    source: &str,
) {
    let SessionError::Language(payload) = error else {
        panic!("expected language payload for {source}: {error}")
    };
    session.collect().unwrap();
    let (descriptor_id, message) = session
        .inspect(&payload, |mut store, value| {
            let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
            let descriptor = object
                .rooted_field(&mut store, 0)?
                .unwrap_anyref()
                .unwrap()
                .rooted_struct(&mut store)?
                .unwrap();
            let descriptor_id = descriptor.rooted_field(&mut store, 0)?.unwrap_i64();
            let text = object
                .rooted_field(&mut store, 1)?
                .unwrap_anyref()
                .unwrap()
                .rooted_array(&mut store)?
                .unwrap();
            let message = text
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>();
            Ok((descriptor_id, message))
        })
        .unwrap();
    assert_eq!(descriptor_id, expected_descriptor, "{source}");
    assert_eq!(
        message,
        expected_message.encode_utf16().collect::<Vec<_>>(),
        "{source}"
    );
}

#[test]
fn private_predicates_and_scalar_comparison_preserve_live_publics_in_both_phases() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        session.enter_namespace("user").unwrap();
        session
            .eval("(def saved-number? cljs.core/number?) (def saved-string? cljs.core/string?)")
            .unwrap();
        session.enter_namespace("suss.core").unwrap();
        session.eval("(def number? (fn [x] false)) (def string? (fn [x] false)) (def > (fn [a b] false)) (def < (fn [a b] false))").unwrap();
        session.enter_namespace("user").unwrap();
        session.eval("(def retained-number? (fn [x] (suss.bootstrap/number? x))) (def retained-string? (fn [x] (suss.bootstrap/string? x))) (def retained-compare suss.core/compare) (def comparator-trace 0)").unwrap();
        session.collect().unwrap();
        for (source, expected) in [
            ("(cljs.core/number? 7)", false),
            ("(cljs.core/string? \"x\")", false),
            ("(let [gt cljs.core/>] (gt 2 1))", false),
            ("(let [lt cljs.core/<] (lt 1 2))", false),
            ("(saved-number? 7)", true),
            ("(saved-string? \"x\")", true),
            ("(retained-number? 7)", true),
            ("(retained-number? \"7\")", false),
            ("(retained-string? \"7\")", true),
            ("(retained-string? 7)", false),
            ("(suss.bootstrap/number? false)", false),
            ("(suss.bootstrap/string? nil)", false),
            ("(suss.bootstrap/number? ##NaN)", true),
            ("(suss.bootstrap/string? (array 1))", false),
        ] {
            boolean(&mut session, source, expected);
        }
        session.enter_namespace("suss.core").unwrap();
        session
            .eval("(def number? (fn [x] true)) (def string? (fn [x] true))")
            .unwrap();
        session.enter_namespace("user").unwrap();
        boolean(&mut session, "(cljs.core/number? \"x\")", true);
        boolean(&mut session, "(retained-number? \"x\")", false);
        boolean(&mut session, "(retained-string? 7)", false);
        for (source, expected) in [
            ("(retained-compare 2 10)", -1.0),
            ("(retained-compare \"2\" \"10\")", 1.0),
            ("(retained-compare ##NaN 1)", 0.0),
            ("(retained-compare -0.0 0.0)", 0.0),
            ("(retained-compare false true)", -1.0),
            ("(retained-compare nil false)", -1.0),
            ("(retained-compare \"\\ud800\\udc00\" \"\\ue000\")", -2048.0),
        ] {
            let value = session.eval(source).unwrap();
            number(&mut session, &value, expected);
        }
        boolean(
            &mut session,
            "(retained-number? (do (def comparator-trace (+ (* comparator-trace 10) 1)) 7))",
            true,
        );
        let value = session.eval("(retained-compare (do (def comparator-trace (+ (* comparator-trace 10) 2)) 1) (do (def comparator-trace (+ (* comparator-trace 10) 3)) 2))").unwrap();
        number(&mut session, &value, -1.0);
        let value = session.eval("comparator-trace").unwrap();
        number(&mut session, &value, 123.0);
        let Err(SessionError::Language(payload)) =
            session.eval("(retained-compare (throw 73) (do (def comparator-trace 999) 2))")
        else {
            panic!("operand throw")
        };
        number(&mut session, &payload, 73.0);
        let value = session.eval("comparator-trace").unwrap();
        number(&mut session, &value, 123.0);
        for (source, expected) in [
            (
                "(retained-compare (throw false) (do (def comparator-trace 999) 2))",
                2,
            ),
            (
                "(retained-compare (throw nil) (do (def comparator-trace 999) 2))",
                0,
            ),
        ] {
            let Err(SessionError::Language(payload)) = session.eval(source) else {
                panic!("language throw: {source}")
            };
            session.collect().unwrap();
            let actual = session
                .inspect(&payload, |mut store, value| {
                    Ok(sentinel_tag(&mut store, &value)?.unwrap())
                })
                .unwrap();
            assert_eq!(actual, expected, "rooted payload: {source}");
            let value = session.eval("comparator-trace").unwrap();
            number(&mut session, &value, 123.0);
        }
        let source = "(retained-compare 2 (array 10))";
        let error = session.eval(source).unwrap_err();
        expect_language_error(
            &mut session,
            error,
            7,
            "Cannot compare values: java.lang.Long and [Ljava.lang.Object;",
            source,
        );
        boolean(&mut session, "(retained-number? 7)", true);
    }
}

#[test]
fn shipped_type_returns_retained_nominal_constructors_in_both_phases() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        session.enter_namespace("user").unwrap();
        session.eval("(deftype ComparatorTypeProbe [value m] cljs.core/IMeta (-meta [this] m) cljs.core/IWithMeta (-with-meta [this metadata] (ComparatorTypeProbe. value metadata)) cljs.core/IComparable (-compare [this other] value)) (deftype OtherComparatorTypeProbe [value m]) (def retained-class ComparatorTypeProbe) (def retained-instance (ComparatorTypeProbe. 17 nil)) (def retained-metadata-instance (with-meta retained-instance {:m 29})) (def retained-type cljs.core/type) (def type-trace 0)").unwrap();
        session.collect().unwrap();
        let original_class = session.eval("retained-class").unwrap();
        let constructor_root = session
            .inspect(&original_class, |mut store, value| {
                value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
            })
            .unwrap();
        for source in [
            "(retained-type retained-instance)",
            "(retained-type retained-metadata-instance)",
        ] {
            let value = session.eval(source).unwrap();
            session.collect().unwrap();
            assert!(
                session
                    .inspect(&value, |store, value| wasmtime::Rooted::ref_eq(
                        &store,
                        &constructor_root,
                        &value.unwrap_anyref().unwrap().unwrap_rooted()
                    ))
                    .unwrap(),
                "{phase:?}: {source}"
            );
        }
        let instance = session.eval("retained-instance").unwrap();
        session.collect().unwrap();
        session
            .inspect(&instance, |mut store, value| {
                let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                let descriptor = object
                    .rooted_field(&mut store, 0)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_struct(&mut store)?
                    .unwrap();
                let name = descriptor
                    .rooted_field(&mut store, 3)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap()
                    .elems(&mut store)?
                    .map(|unit| unit.unwrap_i32() as u16)
                    .collect::<Vec<_>>();
                assert_eq!(
                    name,
                    "user.ComparatorTypeProbe".encode_utf16().collect::<Vec<_>>(),
                    "cache leaves the descriptor's type name intact"
                );
                let protocols = descriptor
                    .rooted_field(&mut store, 2)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                let table = protocols.rooted_elements(&mut store)?;
                assert!(!table.is_empty());
                assert_eq!(table.len() % 2, 0, "protocol table retains key/value pairs");
                Ok(())
            })
            .unwrap();
        boolean(
            &mut session,
            "(identical? (cljs.core/type retained-instance) retained-class)",
            true,
        );
        boolean(
            &mut session,
            "(identical? (suss.core/type (OtherComparatorTypeProbe. 17 nil)) retained-class)",
            false,
        );
        boolean(&mut session, "(nil? (retained-type nil))", true);
        boolean(
            &mut session,
            "(nil? (retained-type (retained-class)))",
            true,
        );
        session
            .eval("(def ComparatorTypeProbe OtherComparatorTypeProbe)")
            .unwrap();
        session.enter_namespace("suss.core").unwrap();
        session
            .eval("(def type (fn [x] nil)) (def nil? (fn [x] false))")
            .unwrap();
        session.enter_namespace("user").unwrap();
        boolean(
            &mut session,
            "(identical? (cljs.core/type retained-instance) nil)",
            true,
        );
        boolean(&mut session, "(identical? (retained-type nil) nil)", true);
        boolean(
            &mut session,
            "(identical? (retained-type retained-instance) retained-class)",
            true,
        );
        boolean(
            &mut session,
            "(identical? (retained-type (do (def type-trace (inc type-trace)) retained-instance)) retained-class)",
            true,
        );
        let value = session.eval("type-trace").unwrap();
        number(&mut session, &value, 1.0);
        // An array's type is not a constructor (#425); values whose
        // constructor boundary is unsupported remain here.
        for source in [
            "(retained-type (fn [x] x))",
        ] {
            let error = session.eval(source).unwrap_err();
            expect_language_error(&mut session, error, 7, "type not supported on this type: function", source);
            boolean(
                &mut session,
                "(identical? (retained-type retained-instance) retained-class)",
                true,
            );
        }
        // Clojure's arity error (ADR-0004), naming the captured core function.
        for (source, count) in [
            ("(retained-type)", 0),
            ("(retained-type retained-instance retained-instance)", 2),
        ] {
            let error = session.eval(source).unwrap_err();
            let message = format!("Wrong number of args ({count}) passed to: clojure.core/type");
            expect_language_error(&mut session, error, 1, &message, source);
            boolean(
                &mut session,
                "(identical? (retained-type retained-instance) retained-class)",
                true,
            );
        }
        for source in [
            "(retained-type retained-instance)",
            "(retained-type retained-metadata-instance)",
        ] {
            let value = session.eval(source).unwrap();
            session.collect().unwrap();
            assert!(
                session
                    .inspect(&value, |store, value| wasmtime::Rooted::ref_eq(
                        &store,
                        &constructor_root,
                        &value.unwrap_anyref().unwrap().unwrap_rooted()
                    ))
                    .unwrap(),
                "retained constructor after redefinition: {source}"
            );
        }
        for (source, expected) in [
            ("(:m (cljs.core/-meta retained-metadata-instance))", 29.0),
            ("(cljs.core/-compare retained-instance nil)", 17.0),
            ("(cljs.core/-compare retained-metadata-instance nil)", 17.0),
        ] {
            let value = session.eval(source).unwrap();
            number(&mut session, &value, expected);
        }
        boolean(
            &mut session,
            "(satisfies? cljs.core/IComparable retained-metadata-instance)",
            true,
        );
        for (source, expected) in [
            ("(retained-type (throw false))", 2),
            ("(retained-type (throw nil))", 0),
        ] {
            let Err(SessionError::Language(payload)) = session.eval(source) else {
                panic!("language throw: {source}")
            };
            session.collect().unwrap();
            let actual = session
                .inspect(&payload, |mut store, value| {
                    Ok(sentinel_tag(&mut store, &value)?.unwrap())
                })
                .unwrap();
            assert_eq!(actual, expected, "rooted payload: {source}");
            boolean(
                &mut session,
                "(identical? (retained-type retained-instance) retained-class)",
                true,
            );
        }
        boolean(
            &mut session,
            "(identical? (retained-type (ExceptionInfo. \"x\" nil nil)) suss.core/ExceptionInfo)",
            true,
        );
    }
}

#[test]
fn scalar_classes_are_canonical_rooted_and_not_callable() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        session.enter_namespace("user").unwrap();
        session.eval("(def retained-type cljs.core/type) (def scalar-number-class (retained-type 7)) (def scalar-double-class (retained-type ##NaN)) (def scalar-string-class (retained-type \"x\")) (def scalar-boolean-class (retained-type false))").unwrap();
        for (original, aliases) in [
            (
                "scalar-number-class",
                ["(retained-type 8)", "(retained-type -8)"],
            ),
            (
                "scalar-double-class",
                ["(retained-type ##NaN)", "(retained-type 0.5)"],
            ),
            (
                "scalar-string-class",
                ["(retained-type \"\")", "(retained-type \"y\")"],
            ),
            (
                "scalar-boolean-class",
                ["(retained-type true)", "(retained-type false)"],
            ),
        ] {
            let original = session.eval(original).unwrap();
            let root = session
                .inspect(&original, |mut store, value| {
                    value.unwrap_anyref().unwrap().to_owned_rooted(&mut store)
                })
                .unwrap();
            for source in aliases {
                let returned = session.eval(source).unwrap();
                session.collect().unwrap();
                assert!(
                    session
                        .inspect(&returned, |store, value| wasmtime::Rooted::ref_eq(
                            &store,
                            &root,
                            &value.unwrap_anyref().unwrap().unwrap_rooted()
                        ))
                        .unwrap(),
                    "canonical scalar class: {source}"
                );
            }
        }
        boolean(
            &mut session,
            "(identical? scalar-number-class scalar-string-class)",
            false,
        );
        boolean(
            &mut session,
            "(identical? scalar-boolean-class scalar-number-class)",
            false,
        );
        boolean(
            &mut session,
            "(identical? scalar-boolean-class scalar-string-class)",
            false,
        );
        session.enter_namespace("suss.core").unwrap();
        session
            .eval(
                "(def type (fn [x] nil)) (def number? (fn [x] false)) (def string? (fn [x] false))",
            )
            .unwrap();
        session.enter_namespace("user").unwrap();
        boolean(&mut session, "(identical? (cljs.core/type 1) nil)", true);
        boolean(
            &mut session,
            "(identical? (retained-type 1) scalar-number-class)",
            true,
        );
        boolean(
            &mut session,
            "(identical? (retained-type \"x\") scalar-string-class)",
            true,
        );
        // Clojure numeric Class values are rooted identities, not conversions.
        boolean(&mut session, "(identical? scalar-number-class scalar-double-class)", false);
        for class in ["scalar-number-class", "scalar-double-class", "scalar-string-class", "scalar-boolean-class"] {
            boolean(&mut session, &format!("(ifn? {class})"), false);
            boolean(&mut session, &format!("(try ({class}) false (catch :default _ true))"), true);
        }
        boolean(&mut session, "(identical? (retained-type 1) scalar-number-class)", true);
    }
}
