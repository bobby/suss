/// JVM Clojure reports spec validation and the macro body separately.
pub fn invalid_bindings() -> impl Iterator<Item = (&'static str, String)> {
    let primary: Vec<String> = serde_json::from_str(include_str!(
        "../../../../results/m12-case-budget/when-let-primary.json"
    ))
    .unwrap();
    assert_eq!(primary.len(), 5);
    [
        "(when-let 17 1)",
        "(when-let [] 1)",
        "(when-let [x] 1)",
        "(when-let [x 1 y 2] x)",
        "(when-let (x 1) 1)",
    ]
    .into_iter()
    .zip(primary)
    .map(|(source, reference)| {
        let expected = suss_reader::forms::read_forms(&reference)
            .unwrap()
            .remove(0);
        let suss_reader::forms::Kind::Vector(messages) = &expected.kind else {
            panic!("primary messages")
        };
        let suss_reader::forms::Kind::String(units) = &messages[1].kind else {
            panic!("actual JVM macro-body message")
        };
        let message = String::from_utf16(units).unwrap();
        // Ordinary JVM macroexpand reports its spec precheck. The direct
        // core macro invocation records the body diagnostic separately.
        // The existing portable adaptation uses compiler spans rather than
        // appending the JVM namespace suffix to this body message.
        let message = message
            .strip_suffix(" in user:")
            .expect("recorded JVM namespace context");
        (source, message.to_owned())
    })
}
