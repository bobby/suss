use suss_cli::portable_session::{RuntimeNumber, Session, SessionValue};

#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn number(session: &mut Session, value: &SessionValue) -> RuntimeNumber {
    session
        .inspect(value, |store, value| {
            Ok(suss_cli::portable_session::runtime_number(store, &value)?.expect("Number layout"))
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> RuntimeNumber {
    let value = session.eval(source).unwrap();
    number(session, &value)
}

fn eval_bool(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            match suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean {other}"),
            }
        })
        .unwrap()
}

#[test]
fn implements_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/implements-cases.json"), None, &mut session);
    }
}

#[test]
fn implements_aliases_user_refers_exclusions_and_gc_preserve_direct_only_test() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("implementation_provider.sus"),
        "(ns implementation-provider) (def implements? (fn [p x] 77))",
    )
    .unwrap();
    let mut session = Session::with_options(suss_cli::portable_session::SessionOptions {
        source_paths: vec![root.path().into()],
        ..Default::default()
    })
    .unwrap();
    session.eval("(ns implementation-referrer (:require [cljs.core :as c] [implementation-provider :as p :refer [implements?]])) (defprotocol Probe (read [x])) (deftype Item [] Probe (read [x] 1)) (deftype Bare []) (def item (Item.)) (def direct (fn [x] (c/implements? Probe x))) (extend-type default Probe (read [x] 9))").unwrap();
    let direct = session.eval("direct").unwrap();
    let item = session.eval("item").unwrap();
    session.collect().unwrap();
    // A referred function owns its name, as in Clojure (#949).
    assert_eq!(eval_number(&mut session, "(implements? Probe item)"), RuntimeNumber::Long(77));
    assert_eq!(
        eval_number(&mut session, "(p/implements? Probe item)"),
        RuntimeNumber::Long(77)
    );
    assert!(eval_bool(&mut session, "(c/implements? Probe item)"));
    assert!(!eval_bool(&mut session, "(c/implements? Probe (Bare.))"));
    assert!(eval_bool(&mut session, "(satisfies? Probe (Bare.))"));
    session.eval("(def direct nil) (def item nil)").unwrap();
    session.collect().unwrap();
    let result = session.invoke(&direct, &[&item]).unwrap();
    assert!(
        session
            .inspect(&result, |mut store, value| Ok(suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
                == 4))
            .unwrap()
    );
    session
        .eval("(ns implementation-excluded (:refer-clojure :exclude [implements?]))")
        .unwrap();
    assert!(matches!(
        session.eval("(implements? nil nil)"),
        Err(suss_cli::portable_session::SessionError::Compile(_))
    ));
    assert!(!eval_bool(
        &mut session,
        "(cljs.core/implements? implementation-referrer/Probe nil)"
    ));
}

#[test]
fn implements_rejects_malformed_macro_calls_and_recovers_after_throw() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval("(defprotocol Probe (read [x])) (deftype Item [] Probe (read [x] 1))")
        .unwrap();
    for source in [
        "(implements?)",
        "(implements? Probe)",
        "(implements? Probe nil 1)",
        "(implements? (do Probe) nil)",
        "(implements? Missing nil)",
        "implements?",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Compile(_))),
            "{source}"
        );
    }
    assert!(matches!(
        session.eval("(implements? Probe (throw 7))"),
        Err(SessionError::Language(_))
    ));
    session.collect().unwrap();
    assert!(eval_bool(&mut session, "(implements? Probe (Item.))"));
}
