//! Check the source module and its compiled function in both phases.
use suss_test_support::compilation_fuel;
use suss_cli::{
    portable_macro_data::FormBridge, portable_macros::CompiledMacros, portable_session::Session,
};
use suss_reader::forms::{Form, Kind};

const DEFINITION: &str = r#"(defmacro function-facts [name]
      (let [info (get (get (get &env :ns) :defs) name)]
        (list 'quote [[(contains? info :fn-var) (get info :fn-var)]
                      [(contains? info :variadic?) (get info :variadic?)]
                      [(contains? info :max-fixed-arity) (get info :max-fixed-arity)]
                      [(contains? info :method-params) (get info :method-params)]
                      [(contains? info :arglists) (get info :arglists)]
                      [(contains? info :arglists-meta) (get info :arglists-meta)]])))"#;

fn normalize(form: &mut Form) {
    form.span = 0..0;
    form.metadata.clear();
    if let Kind::Vector(items) | Kind::List(items) = &mut form.kind {
        for item in items {
            normalize(item);
        }
    }
    if let Kind::Map(items) = &mut form.kind {
        for item in items.iter_mut() {
            normalize(item);
        }
        let mut pairs = items
            .chunks_exact(2)
            .map(|pair| (pair[0].clone(), pair[1].clone()))
            .collect::<Vec<_>>();
        pairs.sort_by_key(|(key, _)| match &key.kind {
            Kind::Keyword(key) => key.name.clone(),
            _ => panic!("Expected primary metadata keyword"),
        });
        *items = pairs
            .into_iter()
            .flat_map(|(key, value)| [key, value])
            .collect();
    }
}

#[test]
fn compiled_argument_lists_preserve_quoted_data_and_actual_file_positions() {
    use suss_cli::portable_session::SessionOptions;
    use suss_compile::portable::resolve::Phase;
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("app.sus");
    let source = format!(
        "(ns app)\n{}{}",
        "\n".repeat(42),
        concat!(
            "(def ^{:arglists '([x] ^{:doc \"rest declaration\"} [x & more])} annotated\n",
            "  (fn ([x] x) ([x & more] x)))\n"
        )
    );
    std::fs::write(&file, source).unwrap();
    let actual_path = file.canonicalize().unwrap().to_str().unwrap().to_owned();
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(
            SessionOptions {
                source_paths: vec![root.path().to_owned()],
                ..SessionOptions::default()
            },
            phase,
        )
        .unwrap();
        session
            .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        macros.define(DEFINITION).unwrap();
        session
            .load_namespace_with_macros("app", &mut macros)
            .unwrap();
        session.enter_namespace("app").unwrap();
        let value = session
            .eval_with_macros("(user/function-facts annotated)", &mut macros)
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.collect().unwrap();
        let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
        fn normalize_file(form: &mut Form, path: &str) {
            match &mut form.kind {
                Kind::Map(items) => {
                    for pair in items.chunks_exact_mut(2) {
                        if matches!(&pair[0].kind, Kind::Keyword(key) if key.name == "file") {
                            assert_eq!(pair[1].kind, Kind::String(path.encode_utf16().collect()));
                            pair[1].kind = Kind::String(
                                "tests/oracle/src/suss_oracle/declaration_runner.cljs"
                                    .encode_utf16()
                                    .collect(),
                            );
                        } else {
                            normalize_file(&mut pair[1], path);
                        }
                    }
                }
                Kind::List(items) | Kind::Vector(items) => {
                    for item in items {
                        normalize_file(item, path);
                    }
                }
                _ => {}
            }
        }
        normalize_file(&mut actual, &actual_path);
        normalize(&mut actual);
        let Kind::Vector(fields) = &actual.kind else { panic!("function facts") };
        let Kind::Vector(arglists) = &fields[4].kind else { panic!("arglists") };
        assert_eq!(arglists[0].kind, Kind::Bool(true));
        assert!(matches!(&arglists[1].kind, Kind::List(items) if !items.is_empty()));
        let result = session.eval("(annotated 22 23)").unwrap();
        assert_eq!(
            bridge.read(&mut session, &result, 0..1).unwrap().kind,
            Kind::Long(22)
        );
    }
}
