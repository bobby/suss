use super::*;

#[test]
fn compiled_when_let_validation_matches_jvm_messages_and_phase_after_gc() {
    #[path = "../../../../tests/support/when_let.rs"]
    mod when_let;
    let mut macros = MacroHost::new().unwrap();
    let function = catalog(&macros.catalog).definitions[&("suss.core".to_owned(), "when-let".to_owned())].clone();
    let capture = macros.session.eval(r#"
      (fn [expand form bindings]
        (try (expand form nil bindings 1)
          (catch :default problem
            [(ex-message problem) (get (ex-data problem) :clojure.error/phase)])))
    "#).unwrap();
    for (source, expected) in when_let::invalid_bindings() {
        let form = read_forms(source).unwrap().remove(0);
        let Kind::List(items) = &form.kind else { panic!("oracle macro call") };
        let bindings = macros.bridge.quote(&mut macros.session, items[1].clone()).unwrap();
        let form = macros.bridge.quote(&mut macros.session, form).unwrap();
        let value = macros.session.invoke(&capture, &[&function, &form, &bindings]).unwrap();
        macros.session.collect().unwrap();
        let observed = macros.bridge.read(&mut macros.session, &value, 0..source.len()).unwrap();
        let Kind::Vector(fields) = &observed.kind else { panic!("validation result") };
        assert_eq!(fields.len(), 2);
        let Kind::String(message) = &fields[0].kind else { panic!("exception message") };
        assert_eq!(String::from_utf16(message).unwrap(), expected);
        assert!(matches!(&fields[1].kind, Kind::Keyword(key)
            if key.namespace.is_none() && key.name == "macro-syntax-check"));
        let recovered = macros.session.eval("(+ 20 22)").unwrap();
        let recovered = macros.bridge.read(&mut macros.session, &recovered, 0..1).unwrap();
        assert!(matches!(recovered.kind, Kind::Long(42)));
    }
}
