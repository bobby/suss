use suss_cli::portable_session::{RuntimeNumber, Session, runtime_number};
use suss_compile::portable_session::sentinel_tag;
use wasmtime::{StoreContextMut, Val};

/// The long `value` holds; panics on any other value.
fn long(store: &mut StoreContextMut<'_, ()>, value: &Val) -> wasmtime::Result<i64> {
    match runtime_number(store, value)? {
        Some(RuntimeNumber::Long(value)) => Ok(value),
        other => panic!("long result, got {other:?}"),
    }
}

#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn named_propertys_match_clojure_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/named-property-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/named-property.cljc")),
            &mut session,
        );
    }
}

#[test]
fn malformed_or_unsupported_named_forms_preserve_session_and_recover() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session
        .eval("(def named-owner (let [n 7] (fn [x] (+ n x)))) (set! (.-cache named-owner) 11)")
        .unwrap();
    for source in [
        "(.-cache)",
        "(.-cache named-owner 1)",
        "(.-cache nil)",
        "(.-1cache named-owner)",
        "(set! (.-1cache named-owner) 3)",
        "(set! (.-cache) 3)",
        "(set! (.-cache nil) 3)",
        "(do (def property-should-not-publish 17) (.-1cache named-owner))",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Compile(_))),
            "{source}"
        );
        session.collect().unwrap();
    }
    assert!(matches!(
        session.eval("property-should-not-publish"),
        Err(SessionError::Compile(_))
    ));
    // Canonical munging makes hyphenated spellings legitimate host names;
    // an absent closure property reads as nil, not an error.
    let absent = session
        .eval("(.-bad-name named-owner)")
        .unwrap();
    session.collect().unwrap();
    session
        .inspect(&absent, |mut store, value| {
            assert_eq!(
                sentinel_tag(&mut store, &value)?.expect("nil ABI"),
                0,
                "absent hyphenated property must be nil after GC"
            );
            Ok(())
        })
        .unwrap();
    for source in ["(set! (.-newField (new NamedUnsupported)) 1)"] {
        // An unresolved constructor is a compile error, not a nil/property fallback.
        assert!(matches!(
            session.eval(source),
            Err(SessionError::Compile(_))
        ));
    }
    session
        .eval("(deftype NamedUnsupported [value]) (def named-instance (NamedUnsupported. 19))")
        .unwrap();
    for source in [
        "(set! (.-newField named-instance) 1)",
        "(set! (.-length \"x\") 0)",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
    }
    let result = session
        .eval("(+ (named-owner 2) (.-cache named-owner) (.-value named-instance))")
        .unwrap();
    session.collect().unwrap();
    session
        .inspect(&result, |mut store, value| {
            assert_eq!(long(&mut store, &value)?, 39);
            Ok(())
        })
        .unwrap();
}

#[test]
fn named_access_uses_canonical_storage_without_changing_raw_lexical_names() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(defprotocol NamedReviewRead (named-review-read [owner])) (deftype NamedReviewReserved [null] NamedReviewRead (named-review-read [owner] null)) (def named-review-reserved (NamedReviewReserved. 7)) (deftype NamedReviewHyphen [some-field]) (def named-review-hyphen (NamedReviewHyphen. 9))").unwrap();
    assert!(matches!(session.eval("(set! (.-null named-review-reserved) 11)"),
        Err(SessionError::Language(_))), "extra instance properties remain unsupported");
    session.collect().unwrap();
    let missing = session.eval("(.-null named-review-reserved)").unwrap();
    session.collect().unwrap();
    session.inspect(&missing, |mut store, value| {
        assert_eq!(sentinel_tag(&mut store, &value)?.expect("nil ABI"), 0,
            "raw absent property must be nil after GC");
        Ok(())
    }).unwrap();
    for (source, expected) in [
        ("(.-null$ named-review-reserved)", 7),
        ("(.-some_field named-review-hyphen)", 9),
    ] {
        let value = session.eval(source).unwrap();
        session.collect().unwrap();
        session.inspect(&value, |mut store, value| {
            assert_eq!(long(&mut store, &value)?, expected, "{source}");
            Ok(())
        }).unwrap();
    }
    // Fields not declared mutable are final, under their munged name too (#278).
    assert!(matches!(session.eval("(set! (.-null$ named-review-reserved) 11)"),
        Err(SessionError::Language(_))), "immutable field write");
    session.collect().unwrap();
    let value = session
        .eval("(named-review-read named-review-reserved)")
        .unwrap();
    session
        .inspect(&value, |mut store, value| {
            assert_eq!(long(&mut store, &value)?, 7);
            Ok(())
        })
        .unwrap();
}

#[test]
fn prototype_and_callable_attributes_are_rejected() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new().unwrap();
    session.eval("(deftype NamedHostBoundary [value]) (def named-host-object (NamedHostBoundary. 7)) (def named-host-function (fn [x] x))").unwrap();
    for source in [
        "(.-prototype NamedHostBoundary)",
        "(.-constructor named-host-object)",
        "(.-length named-host-function)",
        "(.-name named-host-function)",
        "(.-__proto__ named-host-object)",
        "(.-bind named-host-function)",
        "(set! (.-length named-host-function) 3)",
        "(set! (.-prototype NamedHostBoundary) named-host-object)",
    ] {
        assert!(
            matches!(session.eval(source), Err(SessionError::Language(_))),
            "{source}"
        );
        session.collect().unwrap();
    }
    // Declared own fields still take precedence over an inherited method name.
    session.eval("(deftype NamedOwnHostSpelling [toString]) (def named-own-host-spelling (NamedOwnHostSpelling. 23))").unwrap();
    let value = session
        .eval("(.-toString named-own-host-spelling)")
        .unwrap();
    session
        .inspect(&value, |mut store, value| {
            assert_eq!(long(&mut store, &value)?, 23);
            Ok(())
        })
        .unwrap();
}
