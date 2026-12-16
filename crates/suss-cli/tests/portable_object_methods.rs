use suss_cli::portable_session::RuntimeNumber;
use suss_cli::portable_session::Session;

#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;

#[test]
fn object_methods_match_clojure_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/object-method-cases.json"),
            Some(include_str!("../../../tests/oracle/preludes/object-method.cljc")),
            &mut session,
        );
    }
}

#[test]
fn malformed_object_methods_fail_atomically_and_session_recovers() {
    let mut session = Session::new().unwrap();
    // ClojureScript munges ordinary hyphens in Object method names; this is a
    // valid method declaration, not a malformed-method rejection case.
    session
        .eval("(deftype ObjectNamedMethod [] Object (bad-name [this] 83)) (def object-named-method (ObjectNamedMethod.))")
        .unwrap();
    let named_method = session.eval("(.bad-name object-named-method)").unwrap();
    session.collect().unwrap();
    session
        .inspect(&named_method, |store, value| {
            assert_eq!(
                suss_cli::portable_session::runtime_number(store, &value)?,
                Some(RuntimeNumber::Long(83))
            );
            Ok(())
        })
        .unwrap();
    for source in [
        "(do (def object-unpublished 3) (deftype ObjectInvalid [] Object (missing [] 1)))",
        "(deftype ObjectInvalid [] Object (missing [this] object-private-name))",
        "(do (def object-unpublished 3) (deftype ObjectInvalid [] Object (__proto__ [this] 1)))",
        "(do (def object-unpublished 3) (defprotocol ObjectProtoGuard (read-proto [this])) (deftype ObjectInvalid [__proto__] ObjectProtoGuard (read-proto [this] __proto__)))",
        "(deftype ObjectInvalid [] Object (missing [this & rest] 1))",
        "(deftype ObjectInvalid [] Object (missing [this n] (recur this n)))",
    ] {
        let error = session.eval(source).unwrap_err();
        assert!(
            matches!(error, suss_cli::portable_session::SessionError::Compile(_)),
            "{source}: {error:?}"
        );
        if let Some(start) = source.find("__proto__") {
            let suss_cli::portable_session::SessionError::Compile(diagnostic) = &error else {
                unreachable!()
            };
            assert_eq!(diagnostic.span, start..start + "__proto__".len());
            assert!(diagnostic.message.contains("prototype mutation"));
        }
        for name in ["object-unpublished", "ObjectInvalid", "->ObjectInvalid"] {
            assert!(
                session.eval(name).is_err(),
                "published {name} after {source}"
            );
        }
        session.collect().unwrap();
        let value = session.eval("79").unwrap();
        session
            .inspect(&value, |store, value| {
                assert_eq!(
                    suss_cli::portable_session::runtime_number(store, &value)?,
                    Some(RuntimeNumber::Long(79))
                );
                Ok(())
            })
            .unwrap();
    }
}
