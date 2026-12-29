//! Exercise compiled macro declaration records.
use suss_test_support::compilation_fuel;
use suss_cli::{
    portable_macro_data::FormBridge,
    portable_macros::CompiledMacros,
    portable_session::{Session, SessionOptions},
};
use suss_compile::portable::resolve::Phase;
use suss_reader::forms::{Form, Kind};

#[test]
fn declaration_metadata_merge_and_tag_precedence() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        session.enter_namespace("user").unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        macros.set_operation_fuel(compilation_fuel::COMPILATION_FUEL);
        macros
            .define(
                r#"(defmacro projection [name]
          (let [info (get (get (get &env :suss/catalog) :defs) name)]
            (list 'quote [(get info :name) (get info :tag) (get info :ret-tag)
                          (get info :private) (get info :doc)
                          (contains? (get info :meta) :test)
                          (get (get info :meta) :test)])))"#,
            )
            .unwrap();
        for (source, expected) in [
            (
                "(def ^:dynamic f (fn [] 7)) (projection f)",
                "[user/f nil number nil nil false nil]",
            ),
            (
                "(def ^{:tag false} g (fn [] 7)) (projection g)",
                "[user/g false number nil nil false nil]",
            ),
            (
                "(def ^{:tag false} scalar 7) (projection scalar)",
                "[user/scalar number nil nil nil false nil]",
            ),
            (
                "(def ^{:name custom :test true} raw 7) (projection raw)",
                "[custom number nil nil nil false nil]",
            ),
            (
                "(def ^{:top-fn {:name replaced :private false :doc \"override\" :meta {:test :replacement} :ret-tag wrong}} overlay (fn [] 7)) (projection overlay)",
                "[replaced nil number false \"override\" true :replacement]",
            ),
        ] {
            let value = session.eval_with_macros(source, &mut macros).unwrap();
            let bridge = FormBridge::new(&mut session).unwrap();
            session.collect().unwrap();
            let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
            let mut expected = suss_reader::forms::read_forms(expected).unwrap().remove(0);
            normalize(&mut actual);
            normalize(&mut expected);
            assert_eq!(actual, expected, "{phase:?}: {source}");
        }
        macros.define("(defmacro raw-meta [name] (list 'quote (get (get (get (get &env :suss/catalog) :defs) name) :meta)))").unwrap();
        let value = session
            .eval_with_macros(
                "(def ^{:meta [:raw]} pending (raw-meta pending)) pending",
                &mut macros,
            )
            .unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.collect().unwrap();
        let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
        normalize(&mut actual);
        assert_eq!(
            actual.kind,
            Kind::Vector(vec![form(Kind::Keyword(suss_reader::Keyword::new("raw")))])
        );
        macros.define("(defmacro core-file [name] (let [info (get (get (get &env :suss/catalog) :defs) name)] (list 'quote [(get info :file) (get (get info :meta) :file)])))").unwrap();
        session.enter_namespace("cljs.core").unwrap();
        let value = session
            .eval_with_macros(
                "(def core-probe 7) (user/core-file core-probe)",
                &mut macros,
            )
            .unwrap();
        let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
        normalize(&mut actual);
        let file = form(Kind::String("cljs/core.cljs".encode_utf16().collect()));
        assert_eq!(actual.kind, Kind::Vector(vec![file.clone(), file]));
    }
}

fn form(kind: Kind) -> Form {
    Form {
        span: 0..0,
        metadata: vec![],
        kind,
    }
}

#[test]
fn raw_function_metadata_is_preserved_before_completed_callable_overlays() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval(include_str!("../../../runtime/core-import/suss/core.sus"))
            .unwrap();
        session.enter_namespace("user").unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        macros
            .define(
                r#"(defmacro ^{:suss/compiler-catalog true} raw-fields [name]
          (let [info (get (get (get &env :suss/catalog) :defs) name)]
            (list 'quote [[(contains? info :fn-var) (get info :fn-var)]
                          [(contains? info :variadic?) (get info :variadic?)]
                          [(contains? info :max-fixed-arity) (get info :max-fixed-arity)]
                          [(contains? info :method-params) (get info :method-params)]
                          [(contains? info :arglists) (get info :arglists)]
                          [(contains? info :arglists-meta) (get info :arglists-meta)]
                          (contains? info :suss/source-function)])))"#,
            )
            .unwrap();
        macros.set_operation_fuel(suss_test_support::compilation_fuel::COMPILATION_FUEL);
        for (source, expected) in [
            (
                "(def ^{:fn-var true :variadic? true :max-fixed-arity 9 :method-params [[given]] :arglists [[given]] :arglists-meta [nil]} raw-scalar 7) (raw-fields raw-scalar)",
                "[[true true] [true true] [true 9] [true [[given]]] [true [[given]]] [true [nil]] false]",
            ),
            (
                "(def ^{:fn-var false :variadic? true :max-fixed-arity 9 :method-params [[given]] :arglists [[given]] :arglists-meta [nil] :top-fn {}} raw-function (fn [x] x)) (raw-fields raw-function)",
                "[[true true] [true true] [true 9] [true [[given]]] [true [[given]]] [true [nil]] true]",
            ),
            (
                "(def ^{:fn-var false :variadic? true :max-fixed-arity 9 :method-params [[given]] :arglists-meta [nil]} normal-function (fn [x] x)) (raw-fields normal-function)",
                "[[true true] [true false] [true 1] [true ([x])] [true nil] [true ()] true]",
            ),
            (
                "(def ^{:fn-var true :variadic? true :max-fixed-arity 9 :method-params [[given]] :arglists [[given]] :arglists-meta [nil]} staged (fn [x] (raw-fields staged))) (staged 31)",
                "[[true true] [true true] [true 9] [true [[given]]] [true [[given]]] [true [nil]] false]",
            ),
        ] {
            let value = session.eval_with_macros(source, &mut macros).unwrap();
            let bridge = FormBridge::new(&mut session).unwrap();
            session.collect().unwrap();
            let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
            let mut expected = suss_reader::forms::read_forms(expected).unwrap().remove(0);
            normalize(&mut actual);
            normalize(&mut expected);
            assert_eq!(actual, expected, "{phase:?}: {source}");
        }
        // Portable metadata does not create a callable or alter native arity.
        let bridge = FormBridge::new(&mut session).unwrap();
        for (source, number) in [
            ("raw-scalar", 7),
            ("(raw-function 23)", 23),
            ("(normal-function 29)", 29),
        ] {
            let value = session.eval(source).unwrap();
            session.collect().unwrap();
            assert_eq!(
                bridge.read(&mut session, &value, 0..1).unwrap().kind,
                Kind::Long(number)
            );
        }
        macros.define("(defmacro declared-flag [name] (list 'quote (get (get (get (get &env :suss/catalog) :defs) name) :declared)))").unwrap();
        for (source, name, expected) in [
            (
                "(def ^{:declared :marker :fn-var false :method-params [[old]] :arglists '([given])} typed)",
                "typed",
                "[[true true] [false nil] [false nil] [true ([given])] [true (quote ([given]))] [false nil] false]",
            ),
            (
                "(def ^{:declared true :arglists [[given] [more]]} typed-vector)",
                "typed-vector",
                "[[true true] [false nil] [false nil] [true [more]] [true [[given] [more]]] [false nil] false]",
            ),
            (
                "(def ^{:declared true :arglists {:a [x] :b [y]}} typed-map)",
                "typed-map",
                "[[true true] [false nil] [false nil] [true [:b [y]]] [true {:a [x] :b [y]}] [false nil] false]",
            ),
        ] {
            session.eval(source).unwrap();
            let value = session
                .eval_with_macros(&format!("(raw-fields {name})"), &mut macros)
                .unwrap();
            session.collect().unwrap();
            let mut actual = bridge.read(&mut session, &value, 0..1).unwrap();
            let mut expected = suss_reader::forms::read_forms(expected).unwrap().remove(0);
            normalize(&mut actual);
            normalize(&mut expected);
            assert_eq!(actual, expected, "{phase:?}: {source}");
            let value = session
                .eval_with_macros(&format!("(declared-flag {name})"), &mut macros)
                .unwrap();
            assert_eq!(
                bridge.read(&mut session, &value, 0..1).unwrap().kind,
                Kind::Bool(true)
            );
        }
    }
}
fn plain(values: impl IntoIterator<Item = Form>) -> Form {
    form(Kind::Vector(values.into_iter().collect()))
}
fn data(value: &serde_json::Value) -> Form {
    form(match value {
        serde_json::Value::Null => Kind::Nil,
        serde_json::Value::Bool(value) => Kind::Bool(*value),
        serde_json::Value::Number(value) => match value.as_i64() {
            Some(long) => Kind::Long(long),
            None => Kind::Number(value.as_f64().unwrap()),
        },
        serde_json::Value::String(value) => Kind::String(value.encode_utf16().collect()),
        serde_json::Value::Array(values) if values.len() == 2 => {
            match values[0].as_str().unwrap() {
                "vector" => Kind::Vector(values[1].as_array().unwrap().iter().map(data).collect()),
                "seq" => Kind::List(values[1].as_array().unwrap().iter().map(data).collect()),
                "map" => Kind::Map(
                    values[1]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|pair| [data(&pair[0]), data(&pair[1])])
                        .collect(),
                ),
                "set" => Kind::Set(values[1].as_array().unwrap().iter().map(data).collect()),
                "symbol" | "keyword" => {
                    let keyword = values[0] == "keyword";
                    let spelling = values[1].as_str().unwrap();
                    let spelling = if keyword {
                        spelling.strip_prefix(':').unwrap()
                    } else {
                        spelling
                    };
                    let (namespace, name) = spelling
                        .split_once('/')
                        .map_or((None, spelling), |(ns, name)| (Some(ns.to_owned()), name));
                    if keyword {
                        Kind::Keyword(suss_reader::Keyword {
                            namespace,
                            name: name.to_owned(),
                        })
                    } else {
                        Kind::Symbol(suss_reader::Symbol {
                            namespace,
                            name: name.to_owned(),
                        })
                    }
                }
                other => panic!("Unknown primary declaration data {other}"),
            }
        }
        _ => panic!("Invalid primary declaration data"),
    })
}
fn expected(row: &serde_json::Value) -> Form {
    let declarations =
        |values: &serde_json::Value| {
            plain(values.as_array().unwrap().iter().map(|decl| {
                plain([
                    data(&decl[0]),
                    data(&decl[1]),
                    plain(
                        decl[2].as_array().unwrap().iter().map(|field| {
                            plain([data(&field[0]), data(&field[1]), data(&field[2])])
                        }),
                    ),
                ])
            }))
        };
    plain([
        data(&row[0]),
        data(&row[1]),
        declarations(&row[2]),
        declarations(&row[3]),
    ])
}
fn normalize(value: &mut Form) {
    value.span = 0..0;
    value.metadata.clear();
    match &mut value.kind {
        Kind::List(items) | Kind::Vector(items) | Kind::Set(items) => {
            for item in items {
                normalize(item);
            }
        }
        Kind::Map(items) => {
            for item in items.iter_mut() {
                normalize(item);
            }
            let mut pairs = items
                .chunks_exact(2)
                .map(|pair| (pair[0].clone(), pair[1].clone()))
                .collect::<Vec<_>>();
            pairs.sort_by_key(|(key, _)| match &key.kind {
                Kind::Keyword(key) => format!(":{key}"),
                Kind::Symbol(key) => key.to_string(),
                _ => panic!("Unobserved primary metadata key"),
            });
            *items = pairs
                .into_iter()
                .flat_map(|(key, value)| [key, value])
                .collect();
        }
        _ => {}
    }
}
fn vector(value: &mut Form) -> &mut Vec<Form> {
    let Kind::Vector(items) = &mut value.kind else {
        panic!("Expected observation vector");
    };
    items
}
