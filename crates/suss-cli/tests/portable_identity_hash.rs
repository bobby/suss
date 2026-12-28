use suss_compile::portable_session::gc::*;
use suss_cli::portable_session::{Session, SessionValue};
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

fn number(session: &mut Session, value: &SessionValue) -> i64 {
    session
        .inspect(value, |store, value| {
            match suss_cli::portable_session::runtime_number(store, &value)? {
                Some(suss_cli::portable_session::RuntimeNumber::Long(value)) => Ok(value),
                other => panic!("Long layout {other:?}"),
            }
        })
        .unwrap()
}
fn eval_number(session: &mut Session, source: &str) -> i64 {
    let value = session.eval(source).unwrap();
    number(session, &value)
}

#[test]
fn identity_hash_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/identity-hash-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/identity-hash.cljc")),
            &mut session,
        );
    }
}

#[test]
fn identity_uids_remain_owned_stable_and_distinct_across_gc_fragments() {
    let mut session = Session::new().unwrap();
    session.eval("(def identity-f (fn [] 17))").unwrap();
    let first = eval_number(&mut session, "(suss.bootstrap/identity-uid identity-f)");
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(suss.bootstrap/identity-uid identity-f)"),
        first
    );
    assert_eq!(eval_number(&mut session, "(identity-f)"), 17);
    session
        .eval("(deftype IdentityObject [x]) (def identity-o (IdentityObject. 19))")
        .unwrap();
    let second = eval_number(&mut session, "(suss.bootstrap/identity-uid identity-o)");
    assert_ne!(second, first);
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(suss.bootstrap/identity-uid identity-o)"),
        second
    );
    assert_eq!(
        eval_number(&mut session, "(.-x identity-o)"),
        19
    );
}

fn assert_wrong_arity(session: &mut Session, source: &str) {
    let Err(suss_cli::portable_session::SessionError::Language(value)) = session.eval(source) else {
        panic!("exact typed arity boundary: {source}");
    };
    session.collect().unwrap();
    let units = session.inspect(&value, |mut store, value| {
        let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
        let fields = object.rooted_fields(&mut store)?;
        assert_eq!(fields.len(), 5, "ABI2 Error");
        let text = fields[1].unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
        Ok(text.elems(&mut store)?.map(|v| v.unwrap_i32() as u16).collect::<Vec<_>>())
    }).unwrap();
    // Clojure's arity error (ADR-0004).
    let message = String::from_utf16(&units).unwrap();
    assert!(message.starts_with("Wrong number of args ("), "{source}: {message}");
}

#[test]
fn identity_uid_errors_preserve_effects_and_compile_atomicity() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval("(def identity-effects 0) (def identity-survivor (fn [] 17))")
        .unwrap();
    let saved = eval_number(
        &mut session,
        "(suss.bootstrap/identity-uid identity-survivor)",
    );
    for source in ["nil", "false", "17", "\"text\""] {
        assert!(
            matches!(
                session.eval(&format!(
                    "(suss.bootstrap/identity-uid (do (def identity-effects 19) {source}))"
                )),
                Err(SessionError::Language(_))
            ),
            "{source}"
        );
        session.collect().unwrap();
        assert_eq!(
            eval_number(&mut session, "identity-effects"),
            19
        );
        assert_eq!(
            eval_number(
                &mut session,
                "(suss.bootstrap/identity-uid identity-survivor)"
            ),
            saved
        );
        assert_eq!(
            eval_number(&mut session, "(identity-survivor)"),
            17
        );
    }
    for source in [
        "(suss.bootstrap/identity-uid)",
        "(suss.bootstrap/identity-uid 1 2)",
        "suss.bootstrap/identity-uid",
    ] {
        let Err(SessionError::Compile(error)) =
            session.eval(&format!("(def identity-ghost 7) {source}"))
        else {
            panic!("located private adapter guard");
        };
        assert!(error.span.end > error.span.start);
        assert!(matches!(
            session.eval("identity-ghost"),
            Err(SessionError::Compile(_))
        ));
    }
    use suss_compile::portable::{
        prepare_fragment,
        resolve::{Environment, Phase},
    };
    for phase in [Phase::Runtime, Phase::Macro] {
        let fragment = prepare_fragment(
            "(suss.bootstrap/identity-uid (fn [] 1))",
            &Environment::default(),
            phase,
        )
        .unwrap();
        suss_compile::runtime_abi::verify_artifact(
            &fragment.wasm,
            &suss_compile::runtime_abi::Manifest::default(),
        )
        .unwrap();
        assert!(prepare_fragment(
            "(suss.bootstrap/identity-uid)",
            &Environment::default(),
            phase
        )
        .is_err());
    }
}

#[test]
fn explicit_ifn_receiver_preserves_operand_effects_and_unrelated_protocols() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def invoke-effects 0) (def invoke-owner (with-meta (fn [target a] a) {:m false}))")
        .unwrap();
    let saved = eval_number(&mut session, "(suss.bootstrap/identity-uid invoke-owner)");
    assert_eq!(eval_number(&mut session, "(-invoke (do (def invoke-effects 1) invoke-owner) (do (def invoke-effects (+ invoke-effects 10)) 17))"), 17);
    assert_eq!(
        eval_number(&mut session, "invoke-effects"),
        11
    );
    assert_wrong_arity(&mut session, "(-invoke invoke-owner 17 19)");
    session.eval("(def invoke-effects 0)").unwrap();
    assert!(matches!(
        session.eval("(-invoke (throw 19) (do (def invoke-effects 7) 17))"),
        Err(suss_cli::portable_session::SessionError::Language(_))
    ));
    assert_eq!(
        eval_number(&mut session, "invoke-effects"),
        0
    );
    session.collect().unwrap();
    assert_eq!(
        eval_number(&mut session, "(suss.bootstrap/identity-uid invoke-owner)"),
        saved
    );
    assert_eq!(
        eval_number(&mut session, "(-invoke invoke-owner 17)"),
        17
    );
    session.enter_namespace("ordinary-invoke").unwrap();
    session.eval("(defprotocol IFn (-invoke [this a])) (deftype OrdinaryInvoke [] IFn (-invoke [this a] a))").unwrap();
    assert_eq!(
        eval_number(&mut session, "(-invoke (OrdinaryInvoke.) 23)"),
        23
    );
}
