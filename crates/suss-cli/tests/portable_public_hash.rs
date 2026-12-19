use suss_cli::portable_session::{RuntimeNumber, Session, SessionValue};
use suss_cli::portable_session::RuntimeNumber::{Double, Long};
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn number(session: &mut Session, value: &SessionValue) -> RuntimeNumber {
    session
        .inspect(value, |store, value| {
            Ok(suss_cli::portable_session::runtime_number(store, &value)?.expect("Number layout"))
        })
        .unwrap()
}

#[test]
fn public_hash_retains_scalar_branches_and_captured_callable_after_gc() {
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def captured-hash hash)").unwrap();
    session.collect().unwrap();
    // Pinned core.cljs1054–1090 literals; numbers hash as Clojure's hasheq.
    for (source, expected) in [
        ("(captured-hash nil)", 0),
        ("(captured-hash true)", 1231),
        ("(captured-hash false)", 1237),
        ("(captured-hash 0)", 0),
        // A long hashes as Clojure's Murmur3 hashLong (#336).
        ("(captured-hash 2147483648)", 386683422),
        ("(captured-hash ##Inf)", 2146435072),
        ("(captured-hash ##-Inf)", -1048576),
        ("(captured-hash ##NaN)", 2146959360),
        ("(captured-hash \"\")", 0),
    ] {
        let value = session.eval(source).unwrap();
        assert_eq!(number(&mut session, &value), Long(expected), "{source}");
        session.collect().unwrap();
    }
}

#[test]
fn numeric_date_storage_executes_without_full_core() {
    let mut session = Session::new().unwrap();
    session
        .eval("(deftype DateProbe [milliseconds] Object (valueOf [this] milliseconds))")
        .unwrap();
    session
        .eval("(def date-probe (fn [ms] (DateProbe. (suss.bootstrap/f64-time-clip ms))))")
        .unwrap();
    let value = session.eval("(.valueOf (date-probe 17.9))").unwrap();
    assert_eq!(number(&mut session, &value), Long(17));
}

#[test]
fn date_hash_normalizes_numeric_milliseconds_and_keeps_protocol_priority() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    for (milliseconds, stored, hash) in [
        ("-0.0", 0, 0),
        ("-0.9", 0, 0),
        ("17.9", 17, 17),
        ("-17.9", -17, 16),
        ("2147483648.9", 2147483648, -2147483648),
        ("4294967297", 4294967297, 0),
    ] {
        session
            .eval(&format!(
                "(def hash-date (suss.core/date-from-ms {milliseconds}))"
            ))
            .unwrap();
        session.collect().unwrap();
        let value = session.eval("(.valueOf hash-date)").unwrap();
        // Time-clipped milliseconds are a long, as `Date.getTime` is in Clojure.
        assert_eq!(number(&mut session, &value), Long(stored));
        let value = session.eval("(hash hash-date)").unwrap();
        assert_eq!(number(&mut session, &value), Long(hash));
    }
    for milliseconds in [
        "8640000000000001",
        "-8640000000000001",
        "##Inf",
        "##-Inf",
        "##NaN",
    ] {
        session
            .eval(&format!(
                "(def invalid-hash-date (suss.core/date-from-ms {milliseconds}))"
            ))
            .unwrap();
        let value = session.eval("(.valueOf invalid-hash-date)").unwrap();
        assert!(matches!(number(&mut session, &value), Double(value) if value.is_nan()));
        let value = session.eval("(hash invalid-hash-date)").unwrap();
        assert_eq!(number(&mut session, &value), Long(0));
    }
    // Numeric-only construction rejects unsupported Date string/object inputs.
    assert!(matches!(
        session.eval("(suss.core/date-from-ms \"17\")"),
        Err(SessionError::Language(_))
    ));
    session.eval("(def date-method-effects 0) (extend-type suss.core/BootstrapDate Object (valueOf [_] (do (def date-method-effects (+ date-method-effects 1)) 19)))").unwrap();
    let value = session.eval("(hash hash-date)").unwrap();
    assert_eq!(number(&mut session, &value), Long(19));
    session
        .eval("(extend-type suss.core/BootstrapDate IHash (-hash [_] 17))")
        .unwrap();
    session.collect().unwrap();
    let value = session.eval("(hash hash-date)").unwrap();
    assert_eq!(number(&mut session, &value), Long(17));
    let value = session.eval("date-method-effects").unwrap();
    assert_eq!(number(&mut session, &value), Long(1));
}

#[test]
fn public_hash_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/public-hash-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/public-hash.cljc")),
            &mut session,
        );
    }
}

#[test]
fn time_clip_rejects_wrong_storage_and_preserves_effects_and_compile_atomicity() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(def clip-effects 0)").unwrap();
    for source in ["nil", "false", "true", "\"17\"", "(fn [] 17)"] {
        assert!(matches!(session.eval(&format!("(suss.bootstrap/f64-time-clip (do (def clip-effects (+ clip-effects 1)) {source}))")), Err(SessionError::Language(_))), "{source}");
        session.collect().unwrap();
    }
    let value = session.eval("clip-effects").unwrap();
    assert_eq!(number(&mut session, &value), Long(5));
    let value = session.eval("(suss.bootstrap/f64-time-clip -0.9)").unwrap();
    assert_eq!(number(&mut session, &value), Long(0));
    assert!(matches!(
        session.eval("(suss.bootstrap/f64-time-clip (throw 17))"),
        Err(SessionError::Language(_))
    ));
    for source in [
        "(suss.bootstrap/f64-time-clip)",
        "(suss.bootstrap/f64-time-clip 1 2)",
        "suss.bootstrap/f64-time-clip",
    ] {
        let Err(SessionError::Compile(error)) =
            session.eval(&format!("(def clip-ghost 7) {source}"))
        else {
            panic!("private unary adapter must reject {source}");
        };
        assert!(error.span.end > error.span.start);
        assert!(matches!(
            session.eval("clip-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
}
