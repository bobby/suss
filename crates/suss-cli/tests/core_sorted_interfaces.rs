//! Retained sorted protocols on original nominal probes; no tree implementation.
use suss_compile::portable_session::gc::*;
use suss_cli::portable_session::{Session, SessionError, SessionOptions, SessionValue};
use suss_compile::portable::resolve::Phase;

const CORE: &str = include_str!("../../../runtime/core-import/suss/core.sus");
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/sorted-interface.cljc");
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn observation(session: &mut Session, value: &SessionValue) -> serde_json::Value {
    session
        .inspect(value, |mut store, value| {
            if let Some(boolean) = suss_cli::portable_session::sentinel_tag(&mut store, &value)? {
                return Ok(match boolean {
                    2 => serde_json::json!({"tag":"bool", "value":false}),
                    4 => serde_json::json!({"tag":"bool", "value":true}),
                    other => panic!("unexpected scalar sentinel {other}"),
                });
            }
            use suss_compile::portable_session::{RuntimeNumber, runtime_number};
            Ok(match runtime_number(&mut store, &value)?.expect("number") {
                RuntimeNumber::Long(value) => serde_json::json!({"tag":"long", "value":value}),
                RuntimeNumber::Double(value) => {
                    serde_json::json!({"tag":"f64", "bits":format!("{:016x}", value.to_bits())})
                }
            })
        })
        .unwrap()
}

/// `expected` with each integral `f64` as a Clojure long, as `expect_number`
/// observes it.
fn clojure_longs(expected: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match expected {
        Value::Object(fields) if fields.get("tag") == Some(&Value::from("f64")) => {
            let bits = u64::from_str_radix(fields["bits"].as_str().unwrap(), 16).unwrap();
            let value = f64::from_bits(bits);
            if value.is_finite()
                && value.fract() == 0.0
                && !(value == 0.0 && value.is_sign_negative())
                && value.abs() < 9_223_372_036_854_775_808.0
            {
                serde_json::json!({"tag":"long", "value":value as i64})
            } else {
                expected.clone()
            }
        }
        Value::Object(fields) => Value::Object(
            fields.iter().map(|(key, value)| (key.clone(), clojure_longs(value))).collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(clojure_longs).collect()),
        other => other.clone(),
    }
}

// Inspect the actual exception payload, not merely the SessionError variant.
// Arity descriptor ID 1 follows persistent_session.rs; nominal ID 7 is
// numeric::ERROR_GLOBALS (6) + 1, initialized in runtime_abi.rs.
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

fn setup(phase: Phase) -> Session {
    let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
    session.eval(CORE).unwrap();
    session.enter_namespace("user").unwrap();
    jvm_oracle::load_prelude(&mut session, &mut suss_compile::portable_macros::CompiledMacros::new().unwrap(), PRELUDE);
    session.collect().unwrap();
    session
}

fn expect_number(session: &mut Session, source: &str, expected: f64) {
    // Every probe call appends a decimal digit to the long trace; reset it so
    // repeated calls cannot overflow it, as the pinned trace cases do.
    session.eval("(aset sorted-interface-trace 0 0)").unwrap();
    let value = session.eval(source).unwrap_or_else(|error| {
        panic!(
            "{source}: {}",
            suss_cli::portable_repl::error_display(session, &error)
        )
    });
    session.collect().unwrap();
    assert_eq!(
        observation(session, &value),
        clojure_longs(&serde_json::json!({"tag":"f64", "bits":format!("{:016x}",expected.to_bits())})),
        "{source}"
    );
}

#[test]
fn sorted_protocol_cases_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/sorted-interface-cases.json"), Some(PRELUDE), &mut session);
    }
}

#[test]
fn sorted_protocol_aliases_retained_values_reload_and_method_arities() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = setup(phase);
        // Reload the actual retained source, preserving old nominal instances and callees.
        session.eval(CORE).unwrap();
        // Ordinary source sessions have no shipped Var helpers. Install the
        // test replacement from the namespace that owns the definition.
        session.enter_namespace("suss.core").unwrap();
        session.eval("(def install-test-root (fn [v] (def -sorted-seq v)))").unwrap();
        session.enter_namespace("user").unwrap();
        session.collect().unwrap();
        for (protocol, saved) in [
            ("ISorted", "saved-sorted-protocol"),
            ("IComparable", "saved-comparable-protocol"),
        ] {
            for namespace in ["cljs.core", "suss.core"] {
                let implementation =
                    format!("(implements? {namespace}/{protocol} sorted-interface-probe)");
                let value = session.eval(&implementation).unwrap();
                session.collect().unwrap();
                assert_eq!(
                    observation(&mut session, &value),
                    serde_json::json!({"tag":"bool","value":true}),
                    "{phase:?}, {implementation}"
                );
                // Pinned CLJS defprotocol reload creates a fresh public value;
                // method keys and dispatch for old instances remain usable.
                let source = format!("(identical? {namespace}/{protocol} {saved})");
                let value = session.eval(&source).unwrap();
                session.collect().unwrap();
                assert_eq!(
                    observation(&mut session, &value),
                    serde_json::json!({"tag":"bool","value":false}),
                    "{phase:?}, {source}"
                );
            }
        }
        for method in [
            "-sorted-seq",
            "-sorted-seq-from",
            "-entry-key",
            "-comparator",
            "-compare",
        ] {
            let source = format!("(identical? cljs.core/{method} suss.core/{method})");
            let value = session.eval(&source).unwrap();
            session.collect().unwrap();
            assert_eq!(
                observation(&mut session, &value),
                serde_json::json!({"tag":"bool","value":true}),
                "{phase:?}, {source}"
            );
        }
        for (method, args, saved, expected) in [
            (
                "-sorted-seq",
                "sorted-interface-probe true",
                "saved-sorted-seq",
                17.0,
            ),
            (
                "-sorted-seq-from",
                "sorted-interface-probe 5 false",
                "saved-sorted-from",
                12.0,
            ),
            (
                "-entry-key",
                "sorted-interface-probe 8",
                "saved-entry-key",
                25.0,
            ),
            (
                "-compare",
                "sorted-interface-probe 20",
                "saved-compare",
                -3.0,
            ),
        ] {
            for namespace in ["cljs.core", "suss.core"] {
                expect_number(
                    &mut session,
                    &format!("({namespace}/{method} {args})"),
                    expected,
                );
            }
            expect_number(&mut session, &format!("({saved} {args})"), expected);
        }
        for callee in [
            "cljs.core/-comparator",
            "suss.core/-comparator",
            "saved-comparator",
        ] {
            expect_number(
                &mut session,
                &format!("(({callee} sorted-interface-probe) 11 4)"),
                7.0,
            );
        }
        // Test each published signature, including the receiver, one operand short/long.
        for (method, valid) in [
            ("-sorted-seq", vec!["sorted-interface-probe", "true"]),
            (
                "-sorted-seq-from",
                vec!["sorted-interface-probe", "5", "false"],
            ),
            ("-entry-key", vec!["sorted-interface-probe", "8"]),
            ("-comparator", vec!["sorted-interface-probe"]),
            ("-compare", vec!["sorted-interface-probe", "20"]),
        ] {
            let short = valid[..valid.len() - 1].join(" ");
            let long = format!("{} 99", valid.join(" "));
            for (arguments, count) in [(short, valid.len() - 1), (long, valid.len() + 1)] {
                for namespace in ["cljs.core", "suss.core"] {
                    let source = format!("({namespace}/{method} {arguments})");
                    let error = session.eval(&source).unwrap_err();
                    // Clojure's arity error (ADR-0004); the protocol method's
                    // dispatcher is an anonymous function.
                    let message = format!("Wrong number of args ({count}) passed to: fn");
                    expect_language_error(&mut session, error, 1, &message, &source);
                    session.collect().unwrap();
                    expect_number(
                        &mut session,
                        "(saved-compare sorted-interface-probe 20)",
                        -3.0,
                    );
                }
            }
        }
        for (method, source) in [
            ("sorted-seq", "(cljs.core/-sorted-seq unsorted-interface-probe true)"),
            ("sorted-seq-from", "(cljs.core/-sorted-seq-from unsorted-interface-probe 5 false)"),
            ("entry-key", "(cljs.core/-entry-key unsorted-interface-probe 8)"),
            ("comparator", "(cljs.core/-comparator unsorted-interface-probe)"),
            ("compare", "(cljs.core/-compare unsorted-interface-probe 20)"),
        ] {
            let error = session.eval(source).unwrap_err();
            expect_language_error(&mut session, error, 7, &format!("{method} not supported on this type: user.UnsortedInterfaceProbe"), source);
            session.collect().unwrap();
            expect_number(
                &mut session,
                "(saved-compare sorted-interface-probe 20)",
                -3.0,
            );
        }
        // An explicit public redefinition is visible through both namespace aliases;
        // the previously captured protocol function remains callable after GC.
        session.eval("(def old-sorted-method cljs.core/-sorted-seq) (suss.core/install-test-root (fn [coll ascending?] 99))").unwrap();
        session.collect().unwrap();
        for namespace in ["cljs.core", "suss.core"] {
            expect_number(
                &mut session,
                &format!("({namespace}/-sorted-seq sorted-interface-probe true)"),
                99.0,
            );
        }
        expect_number(
            &mut session,
            "(saved-sorted-seq sorted-interface-probe true)",
            17.0,
        );
        session
            .eval("(suss.core/install-test-root old-sorted-method)")
            .unwrap();
        expect_number(
            &mut session,
            "(cljs.core/-sorted-seq sorted-interface-probe true)",
            17.0,
        );
    }
}
