use super::*;

/// defmulti's syntax checks throw Clojure's messages (#30).
#[test]
fn defmulti_validation_matches_clojures_messages() {
    let mut macros = MacroHost::new().unwrap();
    let function = catalog(&macros.catalog).definitions[&("suss.core".to_owned(), "defmulti".to_owned())].clone();
    let capture = macros.session.eval(r#"
      (fn [expand form args]
        (try (apply expand form nil args)
          (catch :default problem (ex-message problem))))
    "#).unwrap();
    for (source, message) in [
        ("(defmulti f identity :default)",
         "The syntax for defmulti has changed. Example: (defmulti name dispatch-fn :default dispatch-value)"),
        ("(defmulti f identity :hierarchy h :other 1)", "Only these options are valid: :default, :hierarchy"),
        ("(defmulti f identity :default 1 :b)", "No value supplied for key: :b"),
    ] {
        let form = read_forms(source).unwrap().remove(0);
        let Kind::List(items) = &form.kind else { panic!("defmulti call") };
        let args = Form { span: form.span.clone(), metadata: Vec::new(), kind: Kind::List(items[1..].to_vec()) };
        let args = macros.bridge.quote(&mut macros.session, args).unwrap();
        let form = macros.bridge.quote(&mut macros.session, form).unwrap();
        let value = macros.session.invoke(&capture, &[&function, &form, &args]).unwrap();
        let observed = macros.bridge.read(&mut macros.session, &value, 0..source.len()).unwrap();
        let Kind::String(found) = &observed.kind else { panic!("exception message for {source}") };
        assert_eq!(String::from_utf16(found).unwrap(), message, "{source}");
    }
}
