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


#[test]
fn mutable_fields_match_jvm_clojure_and_keep_their_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/mutable-field-cases.json"), None, &mut session);
        let value = session.eval("(nil? (read-cell (new MutableCell)))").unwrap();
        let tag = session.inspect(&value, |store, value| {
            suss_compile::portable_session::sentinel_tag(store, &value)
        }).unwrap();
        assert_eq!(tag, Some(suss_compile::runtime_abi::TRUE as u32));
    }
}

#[test]
fn retained_mutable_field_setter_keeps_owner_alive_without_global_roots() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (reader [this]) (setter [this])) (deftype T [^:mutable x] P (reader [this] (fn [] x)) (setter [this] (fn [v] (set! x v)))) (def owner (T. 1))").unwrap();
    let reader = session.eval("(reader owner)").unwrap();
    let setter = session.eval("(setter owner)").unwrap();
    session
        .eval("(def owner nil) (def T nil) (def ->T nil) (def reader nil) (def setter nil)")
        .unwrap();
    session.collect().unwrap();
    let replacement = session.eval("42").unwrap();
    let result = session.invoke(&setter, &[&replacement]).unwrap();
    assert_eq!(number(&mut session, &result), RuntimeNumber::Long(42));
    session.collect().unwrap();
    let result = session.invoke(&reader, &[]).unwrap();
    assert_eq!(number(&mut session, &result), RuntimeNumber::Long(42));
}
