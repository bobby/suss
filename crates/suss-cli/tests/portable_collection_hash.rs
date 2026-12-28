use suss_compile::portable_session::gc::*;
use suss_cli::portable_session::Session;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

/// An exact runtime number: a long, or a double by its bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Number {
    Long(i64),
    Double(u64),
}
/// The expected number for `value`: integral values are longs, as in Clojure.
fn num(value: f64) -> Number {
    if value.is_finite()
        && value.fract() == 0.0
        && !(value == 0.0 && value.is_sign_negative())
        && value.abs() < 9_223_372_036_854_775_808.0
    {
        Number::Long(value as i64)
    } else {
        Number::Double(value.to_bits())
    }
}
fn exact_number(store: impl wasmtime::AsContextMut, value: &wasmtime::Val) -> wasmtime::Result<Number> {
    Ok(
        match suss_compile::portable_session::runtime_number(store, value)?
            .expect("expected a runtime number")
        {
            suss_compile::portable_session::RuntimeNumber::Long(value) => Number::Long(value),
            suss_compile::portable_session::RuntimeNumber::Double(value) => {
                Number::Double(value.to_bits())
            }
        },
    )
}

fn boolean(session: &mut Session, source: &str) -> bool {
    let value = session.eval(source).unwrap();
    session
        .inspect(&value, |mut store, value| {
            match suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap()
            {
                2 => Ok(false),
                4 => Ok(true),
                other => panic!("Boolean layout {other}"),
            }
        })
        .unwrap()
}

#[test]
fn sequential_hash_agrees_across_retained_types_after_gc() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session.eval("(def hash-list (list 1 2)) (def hash-cons (cons 1 (list 2))) (def hash-indexed (array-seq (array 1 2)))").unwrap();
    session.collect().unwrap();
    assert!(boolean(
        &mut session,
        "(= (hash hash-list) (hash hash-cons) (hash hash-indexed))"
    ));
    assert!(boolean(
        &mut session,
        "(= (hash (list)) (hash-ordered-coll (list)))"
    ));
}

#[test]
fn unordered_helper_hash_is_independent_of_input_order() {
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    assert!(boolean(
        &mut session,
        "(= (hash-unordered-coll (list 1 2)) (hash-unordered-coll (list 2 1)))"
    ));
}

#[test]
fn collection_hash_matches_jvm_clojure_and_keeps_its_pinned_suss_values_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/collection-hash-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/collection-hash.cljc")),
            &mut session,
        );
    }
}

#[test]
fn cached_hash_suppresses_effects_and_recovers_after_a_throw() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def guarded-list (list 1 2)) (def hash-effects 0)")
        .unwrap();
    let Err(SessionError::Language(thrown)) = session.eval("(with-redefs [hash-ordered-coll (fn [_] (do (def hash-effects (+ hash-effects 1)) (throw 17)))] (hash guarded-list))") else { panic!("numeric language exception") };
    session
        .inspect(&thrown, |mut store, value| {
            assert_eq!(exact_number(&mut store, &value)?, num(17.0));
            Ok(())
        })
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session, "(= hash-effects 1)"));
    session.eval("(def guarded-hash (hash guarded-list)) (def guarded-meta (with-meta guarded-list nil))").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session,"(with-redefs [hash-ordered-coll (fn [_] (do (def hash-effects (+ hash-effects 1)) 99))] (= (hash guarded-list) (hash guarded-meta) guarded-hash))"));
    assert!(boolean(&mut session, "(= hash-effects 1)"));
    let Err(SessionError::Language(error)) = session.eval("(hash-ordered-coll)") else {
        panic!("typed arity exception")
    };
    session
        .inspect(&error, |mut store, value| {
            let object = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
            let fields = object.rooted_fields(&mut store)?;
            assert_eq!(fields.len(), 5, "ABI2 Error");
            let text = fields[1]
                .unwrap_anyref()
                .unwrap()
                .rooted_array(&mut store)?
                .unwrap();
            let units = text
                .elems(&mut store)?
                .map(|v| v.unwrap_i32() as u16)
                .collect::<Vec<_>>();
            // Clojure's arity error (ADR-0004).
            let message = String::from_utf16(&units).unwrap();
            assert!(message.starts_with("Wrong number of args ("), "{message}");
            Ok(())
        })
        .unwrap();
    session.collect().unwrap();
    assert!(boolean(
        &mut session,
        "(= (hash guarded-list) guarded-hash)"
    ));
}

#[test]
fn element_throw_stops_next_and_cons_cache_survives_gc() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
        .unwrap();
    session.enter_namespace("user").unwrap();
    session
        .eval("(def element-trace 0) (def next-trace 0) (def original-next next)")
        .unwrap();
    for helper in ["hash-ordered-coll", "hash-unordered-coll"] {
        session
            .eval("(def element-trace 0) (def next-trace 0)")
            .unwrap();
        let source = format!("(with-redefs [hash (fn [x] (do (def element-trace (+ (* element-trace 10) x)) (if (= x 2) (throw 17) x))) next (fn [x] (do (def next-trace (+ next-trace 1)) (original-next x)))] ({helper} (list 1 2 3)))");
        let Err(SessionError::Language(thrown)) = session.eval(&source) else {
            panic!("exact element exception")
        };
        session
            .inspect(&thrown, |mut store, value| {
                assert_eq!(exact_number(&mut store, &value)?, num(17.0));
                Ok(())
            })
            .unwrap();
        session.collect().unwrap();
        assert!(boolean(&mut session, "(= element-trace 12)"));
        assert!(boolean(&mut session, "(= next-trace 1)"));
        assert!(boolean(
            &mut session,
            "(= (hash (list 1 2)) (hash-ordered-coll (list 1 2)))"
        ));
    }
    session.eval("(def cached-cons (cons 1 (list 2))) (def cached-cons-hash (hash cached-cons)) (def cached-cons-meta (with-meta cached-cons nil))").unwrap();
    session.collect().unwrap();
    assert!(boolean(&mut session, "(with-redefs [hash-ordered-coll (fn [_] (throw 17))] (= (hash cached-cons) (hash cached-cons-meta) cached-cons-hash))"));
}
