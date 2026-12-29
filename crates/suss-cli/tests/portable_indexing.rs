use suss_compile::portable_session::gc::*;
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
fn indexing_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/indexing-cases.json"), None, &mut session);
    }
}

/// The same corpus through plain `Session::eval`, whose bootstrap lowers
/// `inc`, `dec` and `neg?`.
#[test]
fn bootstrap_indexing_matches_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_bootstrap_matches_jvm(include_str!("../../../tests/oracle/indexing-cases.json"), &mut session, &[]);
    }
}

#[test]
fn indexing_errors_preserve_messages_effects_and_gc_recovery() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def saved-nth nth) (def indexing-values (list 17 19)) (def indexing-effects 0)")
        .unwrap();
    session.collect().unwrap();
    for (source, message) in [
        ("(nth nil \"bad\")", "int requires a number operand"),
        ("(nth nil \"bad\" 17)", "int requires a number operand"),
        ("(nth (list 1) 9)", "Index out of bounds"),
        ("(nth (array 1) -1)", "Index out of bounds"),
        ("(nth \"A\" 1)", "Index out of bounds"),
        ("(nth (seq (array 1)) 9)", "Index out of bounds"),
    ] {
        let Err(SessionError::Language(value)) = session.eval(source) else {
            panic!("typed indexing error: {source}");
        };
        session.collect().unwrap();
        let units = session
            .inspect(&value, |mut store, value| {
                let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
                let fields = object.rooted_fields(&mut store)?;
                assert_eq!(fields.len(), 5, "ABI Error");
                let array = fields[1]
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .unwrap();
                Ok(array
                    .elems(&mut store)?
                    .map(|v| v.unwrap_i32() as u16)
                    .collect::<Vec<_>>())
            })
            .unwrap();
        assert_eq!(units, message.encode_utf16().collect::<Vec<_>>());
        assert_eq!(
            eval_number(&mut session, "(saved-nth indexing-values 1)"),
            RuntimeNumber::Long(19)
        );
    }
    assert!(matches!(
        session.eval("(saved-nth (do (def indexing-effects 17) indexing-values))"),
        Err(SessionError::Language(_))
    ));
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "indexing-effects"),
        RuntimeNumber::Long(17)
    );
    assert_eq!(
        eval_number(&mut session, "(.lastIndexOf indexing-values 17)"),
        RuntimeNumber::Long(0)
    );
    for source in [
        "(neg?)",
        "(neg? 1 2)",
        "(inc)",
        "(inc 1 2)",
        "(dec)",
        "(dec 1 2)",
    ] {
        let Err(SessionError::Compile(error)) = session.eval(source) else {
            panic!("located macro arity: {source}");
        };
        assert!(error.span.end > error.span.start);
        assert!(error.message.contains("one operand"));
    }
    assert!(matches!(
        session.eval("(def indexing-ghost 7) (neg? 1 2)"),
        Err(SessionError::Compile(_))
    ));
    assert!(matches!(
        session.eval("indexing-ghost"),
        Err(SessionError::Compile(_))
    ));
    assert_eq!(
        eval_number(&mut session, "(saved-nth indexing-values 0)"),
        RuntimeNumber::Long(17)
    );
}

#[test]
fn indexing_macros_resolve_aliases_exclusions_shadowing_and_both_phases() {
    use suss_cli::portable_session::SessionError;
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session
        .eval("(ns indexing.alias (:require [cljs.core :as c :refer [inc dec neg?]]))")
        .unwrap();
    assert_eq!(
        eval_number(&mut session, "(c/inc (dec 9))"),
        RuntimeNumber::Long(9)
    );
    assert!(eval_bool(&mut session, "(c/neg? (c/dec 0))"));
    // An own definition replaces an explicit refer, as in Clojure (#949).
    session.eval("(def inc (fn [x] (+ x 100)))").unwrap();
    assert_eq!(eval_number(&mut session, "(inc 1)"), RuntimeNumber::Long(101));
    session.eval("(ns indexing.shadow) (def inc (fn [x] (+ x 100))) (def dec (fn [x] (+ x 200))) (def neg? (fn [x] (+ x 300)))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(+ (inc 1) (dec 2) (neg? 3))"),
        RuntimeNumber::Long(606)
    );
    assert_eq!(
        eval_number(&mut session, "(cljs.core/inc (cljs.core/dec 7))"),
        RuntimeNumber::Long(7)
    );
    assert!(eval_bool(&mut session, "(cljs.core/neg? -1)"));
    session
        .eval("(ns indexing.excluded (:refer-clojure :exclude [inc dec neg?]))")
        .unwrap();
    for source in ["(inc 1)", "(dec 1)", "(neg? -1)"] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Compile(_))),
            "{source}"
        );
    }
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(cljs.core/inc 7)"),
        RuntimeNumber::Long(8)
    );
    for phase in [Phase::Runtime, Phase::Macro] {
        for source in ["(inc 7)", "(dec 7)", "(neg? -1)"] {
            let fragment = prepare_fragment(source, &Environment::default(), phase).unwrap();
            suss_compile::runtime_abi::verify_artifact(
                &fragment.wasm,
                &suss_compile::runtime_abi::Manifest::default(),
            )
            .unwrap();
        }
        for source in ["(inc)", "(dec 1 2)", "(neg?)"] {
            assert!(prepare_fragment(source, &Environment::default(), phase).is_err());
        }
    }
}
