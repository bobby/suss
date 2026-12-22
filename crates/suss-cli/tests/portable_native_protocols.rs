use suss_cli::portable_session::{RuntimeNumber, Session, SessionError, SessionValue};
use suss_compile::portable_session::sentinel_tag;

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
            match sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean {other}"),
            }
        })
        .unwrap()
}

#[test]
fn native_protocols_dispatch_nil_and_scalar_kinds() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x]))").unwrap();
    for (kind, source, expected) in [
        ("nil", "nil", 10i64),
        ("number", "0", 20),
        ("boolean", "false", 30),
        ("string", "\"\"", 40),
        ("function", "(fn [] 1)", 50),
        ("object", "(ExceptionInfo. \"m\" 7 nil)", 60),
    ] {
        session
            .eval(&format!("(extend-type {kind} P (read [x] {expected}))"))
            .unwrap();
        assert_eq!(
            eval_number(&mut session, &format!("(read {source})")),
            RuntimeNumber::Long(expected)
        );
        assert!(eval_bool(&mut session, &format!("(satisfies? P {source})")));
    }
    assert_eq!(
        eval_number(&mut session, "(read (ex-data (new ExceptionInfo \"m\")))"),
        RuntimeNumber::Long(10)
    );
}

#[test]
fn native_protocols_choose_direct_then_specific_then_default_methods() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x])) (deftype Item [] P (read [x] 1)) (deftype Bare []) (def item (Item.)) (def bare (Bare.)) (extend-type default P (read [x] 9))").unwrap();
    assert_eq!(eval_number(&mut session, "(read item)"), RuntimeNumber::Long(1));
    assert_eq!(eval_number(&mut session, "(read bare)"), RuntimeNumber::Long(9));
    assert_eq!(eval_number(&mut session, "(read 7)"), RuntimeNumber::Long(9));
    session
        .eval("(extend-type object P (read [x] 8)) (extend-type number P (read [x] 2))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(read item)"), RuntimeNumber::Long(1));
    assert_eq!(eval_number(&mut session, "(read bare)"), RuntimeNumber::Long(8));
    assert_eq!(eval_number(&mut session, "(read 7)"), RuntimeNumber::Long(2));
    assert!(eval_bool(&mut session, "(satisfies? P false)"));
}

#[test]
fn native_protocol_extensions_remain_live_for_old_dispatchers_after_gc() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x] [x y])) (extend-type number P (read ([x] 1) ([x y] (+ x y))))").unwrap();
    let reader = session.eval("read").unwrap();
    let x = session.eval("7").unwrap();
    let y = session.eval("2").unwrap();
    session.collect().unwrap();
    let value = session.invoke(&reader, &[&x, &y]).unwrap();
    assert_eq!(number(&mut session, &value), RuntimeNumber::Long(9));
    session
        .eval("(extend-type number P (read ([x] 3) ([x y] 4)))")
        .unwrap();
    session.collect().unwrap();
    let value = session.invoke(&reader, &[&x]).unwrap();
    assert_eq!(number(&mut session, &value), RuntimeNumber::Long(3));
    let value = session.invoke(&reader, &[&x, &y]).unwrap();
    assert_eq!(number(&mut session, &value), RuntimeNumber::Long(4));
}

#[test]
fn native_protocol_membership_uses_marker_and_replaced_protocol_value() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P) (extend-type nil P)").unwrap();
    assert!(eval_bool(&mut session, "(satisfies? P nil)"));
    assert!(!eval_bool(&mut session, "(satisfies? P false)"));
    session
        .eval("(defprotocol Q) (extend-type number Q) (def P Q)")
        .unwrap();
    assert!(eval_bool(&mut session, "(satisfies? P 7)"));
    // Native membership reads P's current value; an old P nil marker does not
    // satisfy the replacement Q's native table.
    assert!(!eval_bool(&mut session, "(satisfies? P nil)"));
}

#[test]
fn missing_native_method_preserves_argument_effects_and_language_recovery() {
    let mut session = Session::new().unwrap();
    session
        .eval(
            "(defprotocol P (read [x y])) (def count 0) (def next (fn [] (def count (+ count 1))))",
        )
        .unwrap();
    assert!(matches!(
        session.eval("(read (next) (next))"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(eval_number(&mut session, "count"), RuntimeNumber::Long(2));
    session
        .eval("(extend-type number P (read [x y] (+ x y)))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(read 3 4)"), RuntimeNumber::Long(7));
}

/// Native tables belong to the method wrapper its defprotocol created, not to
/// the public var's current value (#279). As with Clojure protocol fns, which
/// dispatch through their protocol, a captured method keeps dispatching after
/// the var is redefined; the pinned ClojureScript observation errored instead.
#[test]
fn captured_native_dispatcher_reads_current_method_table_after_replacement() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x])) (extend-type number P (read [x] 1)) (def old read) (def read (fn [x] 9))").unwrap();
    assert_eq!(eval_number(&mut session, "(old 7)"), RuntimeNumber::Long(1));
    assert_eq!(eval_number(&mut session, "(read 7)"), RuntimeNumber::Long(9));
    session
        .eval("(defprotocol P (read [x])) (extend-type number P (read [x] 2))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(old 7)"), RuntimeNumber::Long(2));
}

#[test]
fn redeclaration_replaces_protocol_identity_without_changing_saved_dispatchers() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x])) (deftype Item [] P (read [x] 3)) (def item (Item.)) (extend-type number P (read [x] 1)) (def old read) (defprotocol P (read [x]))").unwrap();
    assert!(!eval_bool(&mut session, "(satisfies? P 7)"));
    assert!(!eval_bool(&mut session, "(satisfies? P item)"));
    assert!(eval_bool(&mut session, "(implements? P item)"));
    assert!(matches!(session.eval("(read item)"), Err(SessionError::Language(_))));
    assert!(matches!(
        session.eval("(old 7)"),
        Err(SessionError::Language(_))
    ));
    assert_eq!(eval_number(&mut session, "(old item)"), RuntimeNumber::Long(3));
}

#[test]
fn native_extension_replaces_all_arities_and_recur_changes_receiver() {
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol P (read [x] [x y])) (extend-type number P (read ([x] 1) ([x y] 2))) (def old read) (extend-type number P (read [x] (if (nil? x) 3 (recur nil))))").unwrap();
    assert_eq!(eval_number(&mut session, "(old 7)"), RuntimeNumber::Long(3));
    // The replacement has only one arity: Clojure's arity error, not a
    // dropped operand (ADR-0004), and likewise no undefined parameter.
    assert!(matches!(session.eval("(old 7 8)"), Err(SessionError::Language(_))));
    session
        .eval("(extend-type number P (read [x y] (nil? y)))")
        .unwrap();
    assert!(matches!(session.eval("(old 7)"), Err(SessionError::Language(_))));
    assert!(eval_bool(&mut session, "(old 7 8)") == false);
}

#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn native_protocols_match_clojure_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/native-protocol-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/native-protocol.cljc")),
            &mut session,
        );
    }
}

#[test]
fn native_satisfies_function_is_first_class_and_macro_fallback_observes_redefinition() {
    let mut session = Session::new().unwrap();
    session
        .eval("(defprotocol P) (extend-type number P) (deftype Item [] P)")
        .unwrap();
    let function = session.eval("native-satisfies?").unwrap();
    let protocol = session.eval("P").unwrap();
    let value = session.eval("7").unwrap();
    session.collect().unwrap();
    let result = session.invoke(&function, &[&protocol, &value]).unwrap();
    let truth = session
        .inspect(&result, |mut store, value| {
            Ok(sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(truth, 4);
    assert!(matches!(
        session.invoke(&function, &[&protocol]),
        Err(SessionError::Language(_))
    ));
    assert!(matches!(
        session.invoke(&function, &[&protocol, &value, &value]),
        Err(SessionError::Language(_))
    ));
    session.enter_namespace("suss.core").unwrap();
    session
        .eval("(def native-satisfies? (fn [p x] 9))")
        .unwrap();
    session.enter_namespace("user").unwrap();
    assert_eq!(
        eval_number(&mut session, "(satisfies? P 7)"),
        RuntimeNumber::Long(9)
    );
    assert!(eval_bool(&mut session, "(satisfies? P (Item.))"));
    let result = session.invoke(&function, &[&protocol, &value]).unwrap();
    assert_eq!(
        session
            .inspect(&result, |mut store, value| Ok(sentinel_tag(&mut store, &value)?.unwrap()))
            .unwrap(),
        4
    );
}

#[test]
fn qualified_native_extension_updates_captured_dispatcher_across_namespaces_and_gc() {
    let mut session = Session::new().unwrap();
    session.enter_namespace("protocol.owner").unwrap();
    session
        .eval("(defprotocol P (read [x])) (extend-type number P (read [x] 1))")
        .unwrap();
    session.enter_namespace("protocol.client").unwrap();
    session.eval("(def captured protocol.owner/read)").unwrap();
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(captured 7)"), RuntimeNumber::Long(1));
    session
        .eval("(extend-type number protocol.owner/P (read [x] 2))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(captured 7)"), RuntimeNumber::Long(2));
    assert!(eval_bool(&mut session, "(satisfies? protocol.owner/P 7)"));
    session.enter_namespace("protocol.owner").unwrap();
    session.eval("(def read (fn [x] 9))").unwrap();
    session.enter_namespace("protocol.client").unwrap();
    // The captured wrapper keeps the protocol's own table (#279).
    assert_eq!(eval_number(&mut session, "(captured 7)"), RuntimeNumber::Long(2));
    session
        .eval("(extend-type number protocol.owner/P (read [x] 3))")
        .unwrap();
    session.collect().unwrap();
    assert_eq!(eval_number(&mut session, "(captured 7)"), RuntimeNumber::Long(3));
    assert_eq!(
        eval_number(&mut session, "(protocol.owner/read 7)"),
        RuntimeNumber::Long(9)
    );
}

#[test]
fn extend_type_rejects_protocol_already_implemented_inline_by_deftype() {
    let mut session = Session::new().unwrap();
    session
        .eval(
            "(defprotocol Shape (area [s]))
             (defprotocol Extra (tag [s]))
             (deftype Sq [n] Shape (area [_] (+ n 10)))
             (deftype Rect [n])",
        )
        .unwrap();
    assert!(eval_bool(&mut session, "(satisfies? Shape (Sq. 1))"));
    assert_eq!(eval_number(&mut session, "(area (Sq. 1))"), RuntimeNumber::Long(11));

    // Extending a protocol that deftype already implements inline must throw
    // and leave the inline method intact (#810).
    let err = session
        .eval("(extend-type Sq Shape (area [s] (+ (.-n s) 20)))")
        .unwrap_err();
    assert!(
        matches!(err, SessionError::Language(_)),
        "expected language error when extending inline deftype protocol, got: {err:?}"
    );
    assert_eq!(eval_number(&mut session, "(area (Sq. 1))"), RuntimeNumber::Long(11));

    // Extending a different protocol on Sq still works.
    session
        .eval("(extend-type Sq Extra (tag [s] (+ (.-n s) 100)))")
        .unwrap();
    assert!(eval_bool(&mut session, "(satisfies? Extra (Sq. 1))"));
    assert_eq!(eval_number(&mut session, "(tag (Sq. 1))"), RuntimeNumber::Long(101));

    // Re-extending a non-inline protocol still replaces its method.
    session
        .eval("(extend-type Rect Shape (area [s] (+ (.-n s) 1)))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(area (Rect. 5))"), RuntimeNumber::Long(6));
    session
        .eval("(extend-type Rect Shape (area [s] (+ (.-n s) 2)))")
        .unwrap();
    assert_eq!(eval_number(&mut session, "(area (Rect. 5))"), RuntimeNumber::Long(7));
}
