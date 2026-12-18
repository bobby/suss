//! Execute recursive WIT schemas as native persistent source values.
use std::sync::OnceLock;
use suss_compile::Compiler;
use wasmtime::{
    Config, Engine, Store,
    component::{Component, Instance, Linker, Val},
};

fn instantiate(source: &str, exports: &str) -> (Store<()>, Instance) {
    let wit = format!("package test:composites; world api {{ {exports} }}");
    let bytes = Compiler::new().compile(source, &wit).unwrap();
    run_component(bytes)
}

fn run_component(bytes: Vec<u8>) -> (Store<()>, Instance) {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .gc_heap_initial_size(8 * 1024 * 1024)
            .wasm_function_references(true)
            .wasm_tail_call(true)
            .wasm_exceptions(true)
            .wasm_component_model(true)
            .wasm_component_model_async(true)
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        Engine::new(&config).unwrap()
    });
    let component = Component::new(engine, bytes).unwrap();
    assert_eq!(component.component_type().imports(engine).count(), 0);
    let mut store = Store::new(engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(engine)
        .instantiate(&mut store, &component)
        .unwrap();
    store.set_fuel(100_000_000).unwrap();
    (store, instance)
}

#[test]
fn wit_tuple_fields_use_native_lists_and_retain_values_after_gc() {
    let (mut store, instance) = instantiate(
        "(def saved (atom nil))
         (defn ^:export bump [x]
           (let [y (conj (rest x) (inc (first x)))] (reset! saved y) y))
         (defn ^:export recall [] @saved)",
        "type row = tuple<s64, string, option<bool>>;
         export bump: func(x: row) -> row; export recall: func() -> row;",
    );
    type Row = (i64, String, Option<bool>);
    let bump = instance
        .get_typed_func::<(Row,), (Row,)>(&mut store, "bump")
        .unwrap();
    let recall = instance
        .get_typed_func::<(), (Row,)>(&mut store, "recall")
        .unwrap();
    for flag in [None, Some(false), Some(true)] {
        let text = "left λ\0🦀".to_owned();
        let expected = (9007199254740994_i64, text.clone(), flag);
        assert_eq!(
            bump.call(&mut store, ((9007199254740993, text, flag),))
                .unwrap(),
            (expected.clone(),)
        );
        store.gc(None).unwrap();
        assert_eq!(recall.call(&mut store, ()).unwrap(), (expected,));
    }
}

#[test]
fn wit_nested_options_results_and_void_results_single_field_tuples_remain_distinct() {
    let (mut store, instance) = instantiate(
        "(defn ^:export nested [x] x) (defn ^:export either [x] x)
         (defn ^:export void-result [x] x) (defn ^:export single [x] x)",
        "export nested: func(x: option<option<s64>>) -> option<option<s64>>;
         export either: func(x: result<f32, f64>) -> result<f32, f64>;
         type one = tuple<s64>;
         export void-result: func(x: result) -> result; export single: func(x: one) -> one;",
    );
    let nested = instance
        .get_typed_func::<(Option<Option<i64>>,), (Option<Option<i64>>,)>(&mut store, "nested")
        .unwrap();
    for value in [None, Some(None), Some(Some(i64::MIN)), Some(Some(i64::MAX))] {
        assert_eq!(nested.call(&mut store, (value,)).unwrap(), (value,));
    }
    let result = instance
        .get_typed_func::<(Result<f32, f64>,), (Result<f32, f64>,)>(&mut store, "either")
        .unwrap();
    for value in [Ok(-0.0_f32), Ok(1.5), Err(-0.0_f64), Err(f64::MAX)] {
        let actual = result.call(&mut store, (value,)).unwrap().0;
        match (actual, value) {
            (Ok(a), Ok(b)) => assert_eq!(a.to_bits(), b.to_bits()),
            (Err(a), Err(b)) => assert_eq!(a.to_bits(), b.to_bits()),
            pair => panic!("result case changed: {pair:?}"),
        }
    }
    let void_result = instance
        .get_typed_func::<(Result<(), ()>,), (Result<(), ()>,)>(&mut store, "void-result")
        .unwrap();
    for value in [Ok(()), Err(())] {
        assert_eq!(void_result.call(&mut store, (value,)).unwrap(), (value,));
    }
    let single = instance
        .get_typed_func::<((i64,),), ((i64,),)>(&mut store, "single")
        .unwrap();
    assert_eq!(
        single.call(&mut store, ((i64::MIN,),)).unwrap(),
        ((i64::MIN,),)
    );
}

#[test]
fn wit_records_and_nested_lists_use_generated_records_and_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let wit = dir.path().join("api.wit");
    let app = dir.path().join("app.sus");
    std::fs::write(
        &wit,
        "package test:record-values@1.2.3;
      interface values {
        record entry { id: u64, label: string, enabled: option<bool> }
        type batch = list<entry>;
        amend: func(x: entry) -> entry;
        append: func(xs: batch) -> batch;
      } world api { export values; }",
    )
    .unwrap();
    std::fs::write(
        &app,
        "(ns app)
         (defn amend [x] (assoc x :label (str (:label x) \"!\")))
         (defn append [xs] (conj xs (suss.wit/->Entry 18446744073709551615N \"added 🦀\" nil)))",
    )
    .unwrap();
    let bytes = suss_compile::portable_aot::compile_file(
        &app,
        &wit,
        Some("api"),
        &[],
        &[
            (
                "test:record-values/values@1.2.3#amend".into(),
                suss_reader::Symbol::namespaced("app", "amend"),
            ),
            (
                "test:record-values/values@1.2.3#append".into(),
                suss_reader::Symbol::namespaced("app", "append"),
            ),
        ],
    )
    .unwrap();
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_tail_call(true)
        .wasm_exceptions(true)
        .wasm_component_model(true)
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = Engine::new(&config).unwrap();
    let component = Component::new(&engine, bytes).unwrap();
    assert_eq!(component.component_type().imports(&engine).count(), 0);
    let interface = component
        .get_export_index(None, "test:record-values/values@1.2.3")
        .unwrap();
    for name in ["entry", "batch"] {
        assert!(component.get_export_index(Some(&interface), name).is_some());
    }
    let amend = component
        .get_export_index(Some(&interface), "amend")
        .unwrap();
    let append = component
        .get_export_index(Some(&interface), "append")
        .unwrap();
    let mut store = Store::new(&engine, ());
    store.set_fuel(100_000_000).unwrap();
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &component)
        .unwrap();
    let entry = |id, label: &str, enabled: Option<bool>| {
        Val::Record(vec![
            ("id".into(), Val::U64(id)),
            ("label".into(), Val::String(label.into())),
            (
                "enabled".into(),
                Val::Option(enabled.map(|b| Box::new(Val::Bool(b)))),
            ),
        ])
    };
    let input = entry(u64::MAX, "λ\0🦀", Some(false));
    let amend = instance.get_func(&mut store, &amend).unwrap();
    let mut result = [Val::Bool(false)];
    amend
        .call(&mut store, &[input.clone()], &mut result)
        .unwrap();
    assert_eq!(result[0], entry(u64::MAX, "λ\0🦀!", Some(false)));
    store.gc(None).unwrap();
    let append = instance.get_func(&mut store, &append).unwrap();
    append
        .call(&mut store, &[Val::List(vec![input.clone()])], &mut result)
        .unwrap();
    assert_eq!(
        result[0],
        Val::List(vec![input, entry(u64::MAX, "added 🦀", None)])
    );
}

#[test]
fn empty_canonical_products_are_diagnosed_before_source_macros() {
    let source = "(defmacro explode [] (throw 17)) (defn ^:export value [x] (explode))";
    for (wit, message) in [
        (
            "package test:invalid; world api { type empty = tuple<>; export value: func(x: empty) -> empty; }",
            "tuple requires at least one",
        ),
        (
            "package test:invalid; interface values { record empty {} value: func(x: empty) -> empty; } world api { export values; }",
            "record requires at least one",
        ),
    ] {
        let error = Compiler::new()
            .compile(source, wit)
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
        assert!(
            !error.contains("macro expansion"),
            "source macro ran: {error}"
        );
    }
}

fn complete<F: std::future::Future>(future: F) -> F::Output {
    use std::{
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
    };
    struct WakeCurrent(std::thread::Thread);
    impl Wake for WakeCurrent {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(WakeCurrent(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "canonical async call timed out"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(100));
            }
        }
    }
}

#[test]
fn nested_lists_and_optional_lists_execute_core_conj_in_sync_and_async_modes() {
    let (mut store, instance) = instantiate(
        "(defn ^:export nested [xs] (conj xs [-1]))
         (defn ^:export async-nested [xs] (nested xs))
         (defn ^:export maybe [x] (when-some [values x] (conj values 1.5)))
         (defn ^:export async-maybe [x] (maybe x))",
        "export nested: func(xs: list<list<s32>>) -> list<list<s32>>;
         export async-nested: async func(xs: list<list<s32>>) -> list<list<s32>>;
         export maybe: func(x: option<list<f64>>) -> option<list<f64>>;
         export async-maybe: async func(x: option<list<f64>>) -> option<list<f64>>;",
    );
    let input = Val::List(vec![
        Val::List(vec![Val::S32(i32::MIN), Val::S32(i32::MAX)]),
        Val::List(vec![]),
    ]);
    let expected = Val::List(vec![
        Val::List(vec![Val::S32(i32::MIN), Val::S32(i32::MAX)]),
        Val::List(vec![]),
        Val::List(vec![Val::S32(-1)]),
    ]);
    for (name, asynchronous) in [("nested", false), ("async-nested", true)] {
        let function = instance.get_func(&mut store, name).unwrap();
        for _ in 0..20 {
            let mut output = [Val::Bool(false)];
            if asynchronous {
                complete(function.call_async(&mut store, &[input.clone()], &mut output)).unwrap();
            } else {
                function
                    .call(&mut store, &[input.clone()], &mut output)
                    .unwrap();
            }
            assert_eq!(output[0], expected);
            store.gc(None).unwrap();
        }
    }
    for name in ["maybe", "async-maybe"] {
        let function = instance
            .get_typed_func::<(Option<Vec<f64>>,), (Option<Vec<f64>>,)>(&mut store, name)
            .unwrap();
        for value in [None, Some(vec![]), Some(vec![-1.0, 0.5])] {
            let expected = value.as_ref().map(|v| {
                let mut v = v.clone();
                v.push(1.5);
                v
            });
            let output = if name.starts_with("async-") {
                complete(function.call_async(&mut store, (value,))).unwrap()
            } else {
                function.call(&mut store, (value,)).unwrap()
            };
            assert_eq!(output, (expected,));
            store.gc(None).unwrap();
        }
    }
}

#[test]
fn large_tuple_arguments_and_async_results_use_indirect_canonical_records() {
    let members = vec!["s64"; 19].join(", ");
    let (mut store, instance) = instantiate(
        "(defn ^:export rotate [x] (apply list (conj (vec (rest x)) (first x))))
         (defn ^:export async-rotate [x] (rotate x))",
        &format!(
            "type row = tuple<{members}>; export rotate: func(x: row) -> row;
                  export async-rotate: async func(x: row) -> row;"
        ),
    );
    let values = (0..19)
        .map(|i| Val::S64(9007199254740993 + i))
        .collect::<Vec<_>>();
    let mut expected = values[1..].to_vec();
    expected.push(values[0].clone());
    for name in ["rotate", "async-rotate"] {
        let function = instance.get_func(&mut store, name).unwrap();
        for _ in 0..20 {
            let mut output = [Val::Bool(false)];
            if name.starts_with("async-") {
                complete(function.call_async(
                    &mut store,
                    &[Val::Tuple(values.clone())],
                    &mut output,
                ))
                .unwrap();
            } else {
                function
                    .call(&mut store, &[Val::Tuple(values.clone())], &mut output)
                    .unwrap();
            }
            assert_eq!(output[0], Val::Tuple(expected.clone()));
            store.gc(None).unwrap();
        }
    }
}

fn native_file(source: &str, exports: &str, names: &[&str]) -> (Store<()>, Instance) {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("app.suss");
    let wit = dir.path().join("api.wit");
    std::fs::write(
        &script,
        format!("(ns app (:require [suss.wit :as wit] [suss.result :as result]))\n{source}"),
    )
    .unwrap();
    std::fs::write(
        &wit,
        format!("package test:bindings; world api {{ {exports} }}"),
    )
    .unwrap();
    let mappings = names
        .iter()
        .map(|name| {
            (
                name.to_string(),
                suss_reader::Symbol::namespaced("app", *name),
            )
        })
        .collect::<Vec<_>>();
    run_component(
        suss_compile::portable_aot::compile_file(&script, &wit, Some("api"), &[], &mappings)
            .unwrap(),
    )
}

#[test]
fn wit_native_nested_presence_and_typed_failures() {
    let (mut store, instance) = native_file(
        "(defn round [x]
           (if (result/ok? x)
             (let [p (result/unwrap! x)]
               (result/ok (if (nil? p) nil (wit/present (wit/value p)))))
             (try (result/unwrap! x)
                  (catch :default e (result/err (:error (ex-data e)))))))",
        "type flag = option<bool>; type nested = option<option<flag>>;
         type outcome = result<nested, u64>; export round: func(x: outcome) -> outcome;",
        &["round"],
    );
    type Outcome = Result<Option<Option<Option<bool>>>, u64>;
    let round = instance
        .get_typed_func::<(Outcome,), (Outcome,)>(&mut store, "round")
        .unwrap();
    for value in [
        Ok(None),
        Ok(Some(None)),
        Ok(Some(Some(None))),
        Ok(Some(Some(Some(false)))),
        Ok(Some(Some(Some(true)))),
        Err(u64::MAX),
    ] {
        assert_eq!(round.call(&mut store, (value,)).unwrap(), (value,));
    }
}

#[test]
fn wit_native_records_and_tuple_lists_survive_gc() {
    let (mut store, instance) = native_file(
        "(def saved (atom nil))
         (defn save [pair]
           (let [user (first pair)]
             (when (and (list? pair) (record? user)
                        (= user (wit/->User (:id user) false))
                        (= (first (conj pair 7)) 7))
               (reset! saved (list (assoc user :enabled nil) (first (rest pair))))))
           nil)
         (defn recall [] @saved)",
        "record user { id: u64, enabled: option<bool> }
         type pair = tuple<user, string>;
         export save: func(x: pair); export recall: func() -> pair;",
        &["save", "recall"],
    );
    let pair = |flag: Option<bool>| {
        Val::Tuple(vec![
            Val::Record(vec![
                ("id".into(), Val::U64(u64::MAX)),
                (
                    "enabled".into(),
                    Val::Option(flag.map(|b| Box::new(Val::Bool(b)))),
                ),
            ]),
            Val::String("λ".into()),
        ])
    };
    instance
        .get_func(&mut store, "save")
        .unwrap()
        .call(&mut store, &[pair(Some(false))], &mut [])
        .unwrap();
    store.gc(None).unwrap();
    let mut output = [Val::Bool(false)];
    instance
        .get_func(&mut store, "recall")
        .unwrap()
        .call(&mut store, &[], &mut output)
        .unwrap();
    assert_eq!(output, [pair(None)]);
}

#[test]
fn wit_native_values_across_fragments_and_scalar_options() {
    let (mut store, instance) = native_file(
        r##"(defn truth [x] (if-some [y x] (if (if-let [v y] v false) true false) nil))
           (defn text [s] s)
           (defn empty [n] (if (nil? n) nil []))
           (defn bare [x] (if (result/payload? x) (throw "payload") x))
           (defn verify []
             (let [e (result/err nil) v [:err "application data"]
                   r (result/ok v) p (wit/present nil)
                   calls (atom 0)
                   bound (when-some [flag (do (swap! calls inc) false)] flag)
                   cleaned (atom 0)
                   caught (try (result/unwrap! e)
                               (catch :default ex (ex-data ex))
                               (finally (swap! cleaned inc)))]
               (and (= false bound) (= 1 @calls)
                    (= :else (if-let [v false] :unexpected :else))
                    (nil? (if-some [x nil] :unexpected))
                    (= 7 (if-some [[x] [7]] x :missing))
                    (= 1 @cleaned) (identical? e (:result caught))
                    (contains? caught :error) (nil? (:error caught))
                    (result/err? e) (result/payload? e)
                    (not= e (result/err)) (not= (result/ok) (result/ok nil))
                    (nil? (result/unwrap! (result/ok)))
                    (= v (result/unwrap! r)) (not (result/result? v))
                    (= :void (result/match (result/err) identity (fn [] :void)))
                    (nil? (result/match e identity identity))
                    (= r (result/ok v)) (= (hash r) (hash (result/ok v)))
                    (= e (result/err nil)) (= (hash e) (hash (result/err nil)))
                    (= p (wit/present nil)) (= (hash p) (hash (wit/present nil)))
                    (= "#suss.result.Ok[]" (pr-str (result/ok)))
                    (= "#suss.result.Err[nil]" (pr-str e))
                    (= "#suss.wit.Present[nil]" (pr-str p))
                    (not (wit/present? {:payload nil}))
                    (not (result/result? {:args [nil]})))))"##,
        "export truth: func(x: option<bool>) -> option<bool>;
         export text: func(x: option<string>) -> option<string>;
         export empty: func(n: option<u32>) -> option<list<u8>>;
         export bare: func(x: result) -> result;
         export verify: func() -> bool;",
        &["truth", "text", "empty", "bare", "verify"],
    );
    let verify = instance
        .get_typed_func::<(), (bool,)>(&mut store, "verify")
        .unwrap();
    assert!(verify.call(&mut store, ()).unwrap().0);
    let truth = instance
        .get_typed_func::<(Option<bool>,), (Option<bool>,)>(&mut store, "truth")
        .unwrap();
    for x in [None, Some(false), Some(true)] {
        assert_eq!(truth.call(&mut store, (x,)).unwrap(), (x,));
    }
    let text = instance
        .get_typed_func::<(Option<String>,), (Option<String>,)>(&mut store, "text")
        .unwrap();
    for s in [None, Some(String::new()), Some("λ".to_owned())] {
        assert_eq!(text.call(&mut store, (s.clone(),)).unwrap(), (s,));
    }
    let empty = instance
        .get_typed_func::<(Option<u32>,), (Option<Vec<u8>>,)>(&mut store, "empty")
        .unwrap();
    for x in [None, Some(0)] {
        assert_eq!(empty.call(&mut store, (x,)).unwrap(), (x.map(|_| vec![]),));
    }
    let bare = instance
        .get_typed_func::<(Result<(), ()>,), (Result<(), ()>,)>(&mut store, "bare")
        .unwrap();
    for x in [Ok(()), Err(())] {
        assert_eq!(bare.call(&mut store, (x,)).unwrap(), (x,));
    }
}

#[test]
fn wit_native_indirect_tuple_evaluates_fields_once_in_order() {
    let (mut store, instance) = native_file(
        r#"(defn round [row]
             (let [effects (atom [])
                   mark (fn [n value] (swap! effects conj n) value)
                   [one wide flag label rest-fields] row
                   copy (list (mark 1 (list (first one))) (mark 2 wide)
                              (mark 3 flag) (mark 4 label) (mark 5 rest-fields))]
               (if (and (list? row) (list? one) (list? rest-fields)
                        (= 1 (count one)) (= false flag)
                        (= [1 2 3 4 5] @effects))
                 copy (throw "invalid list or field order"))))"#,
        "type one = tuple<u64>;
         type many = tuple<u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64>;
         type row = tuple<one,u64,option<bool>,string,many>;
         export round: func(value: row) -> row;",
        &["round"],
    );
    let row = Val::Tuple(vec![
        Val::Tuple(vec![Val::U64(u64::MAX)]),
        Val::U64(9007199254740993),
        Val::Option(Some(Box::new(Val::Bool(false)))),
        Val::String("🦀".into()),
        Val::Tuple((0..12).map(Val::U64).collect()),
    ]);
    let mut output = [Val::Bool(false)];
    instance
        .get_func(&mut store, "round")
        .unwrap()
        .call(&mut store, std::slice::from_ref(&row), &mut output)
        .unwrap();
    assert_eq!(output, [row]);
}

#[test]
fn wit_native_literal_field_names_remain_keywords() {
    let (mut store, instance) = native_file(
        "(defn round [x]
           (if (and (record? x) (= 42 (:nil x)) (:true x) (= false (:false x)))
             (wit/->Flags (:nil x) (:true x) (:false x))
             (throw :field-mismatch)))",
        "record %flags { nil: u64, true: bool, false: bool }
         export round: func(x: %flags) -> %flags;",
        &["round"],
    );
    let row = Val::Record(vec![
        ("nil".into(), Val::U64(42)),
        ("true".into(), Val::Bool(true)),
        ("false".into(), Val::Bool(false)),
    ]);
    let mut output = [Val::Bool(false)];
    instance
        .get_func(&mut store, "round")
        .unwrap()
        .call(&mut store, std::slice::from_ref(&row), &mut output)
        .unwrap();
    assert_eq!(output, [row]);
}

#[test]
fn wit_native_does_not_expose_replacement_paths_for_generated_types() {
    let wit = "package test:reserved; world api {
        record row { id: u64 }
        export run: func(x: row) -> row;
    }";
    for replacement in [
        "(set! wit/Row suss.core/PersistentArrayMap)",
        "(set! result/ok? (fn [v] true))",
        "(with-redefs [result/ok? (fn [v] true)] true)",
        "(alter-var-root #'wit/Present (fn [_] wit/Row))",
    ] {
        let source = format!(
            "(ns app (:require [suss.wit :as wit] [suss.result :as result]))
                              (defn ^:export run [x] {replacement} x)"
        );
        let error = Compiler::new()
            .compile(&source, wit)
            .err()
            .expect("binding override");
        assert!(
            error.to_string().contains("generated WIT binding"),
            "{replacement}: {error}"
        );
    }
}

#[test]
fn wit_native_shapes_without_namespace_or_require() {
    let (mut store, instance) = instantiate(
        "(defn ^:export check [r]
           (let [row (suss.result/unwrap! r) pair (:pair row)]
             (and (record? row) (list? pair) (false? (first pair))
                  (= (suss.wit/present nil) (second pair)))))",
        "record row { pair: tuple<option<bool>, option<option<bool>>> }
         export check: func(r: result<row,string>) -> bool;",
    );
    let row = Val::Record(vec![(
        "pair".into(),
        Val::Tuple(vec![
            Val::Option(Some(Box::new(Val::Bool(false)))),
            Val::Option(Some(Box::new(Val::Option(None)))),
        ]),
    )]);
    let mut out = [Val::Bool(false)];
    instance
        .get_func(&mut store, "check")
        .unwrap()
        .call(
            &mut store,
            &[Val::Result(Ok(Some(Box::new(row))))],
            &mut out,
        )
        .unwrap();
    assert_eq!(out, [Val::Bool(true)]);
}
