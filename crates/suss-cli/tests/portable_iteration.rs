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

#[test]
fn iteration_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/iteration-cases.json"), None, &mut session);
    }
}

#[test]
fn retained_iterators_and_reverse_views_survive_gc_and_explicit_adapter_errors() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval_privileged(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def iteration-array (array 17 19)) (def retained-iterator (-iterator (seq iteration-array))) (def retained-reverse (rseq [17 19]))").unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(.next retained-iterator)"),
        RuntimeNumber::Long(17)
    );
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(.next retained-iterator)"),
        RuntimeNumber::Long(19)
    );
    assert_eq!(
        eval_number(&mut session, "(first retained-reverse)"),
        RuntimeNumber::Long(19)
    );
    for source in ["(rseq)", "(rseq (seq iteration-array))"] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        session.collect().unwrap();
        assert_eq!(
            eval_number(&mut session, "(count iteration-array)"),
            RuntimeNumber::Long(2)
        );
        assert_eq!(
            eval_number(&mut session, "(first retained-reverse)"),
            RuntimeNumber::Long(19)
        );
    }
    session
        .eval("(aset iteration-array 1 23)")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(let [a (array 1 2 3) t (rest (seq a))] (aset a 1 9) (first t))"),
        RuntimeNumber::Long(9)
    );
    assert_eq!(
        eval_number(&mut session, "(first retained-reverse)"),
        RuntimeNumber::Long(19)
    );
    assert_eq!(
        // Arrays don't grow (#425): the iterator has read both elements.
        eval_number(&mut session, "(if (.hasNext retained-iterator) 1 0)"),
        RuntimeNumber::Long(0)
    );
    assert_eq!(
        eval_number(&mut session, "(count retained-reverse)"),
        RuntimeNumber::Long(2)
    );
}
