//! Independent native values exercise the export-only ordinary codecs.
use super::{artifact, drive, engine};
#[path = "ordinary_export_values.rs"]
mod ordinary;
use ordinary::{assert_native, ordinary_packet};
use suss_compile::portable_aot::{AotOptions, compile_file_with_options};
use suss_reader::Symbol;
use wasmtime::{
    Store,
    component::{Component, Linker, Val},
};

const WIT: &str = r#"package test:standalone-shapes@1.0.0;
world api {
 flags rights { read, write, execute }
 enum category { first, middle, last }
 variant selected { empty, data(tuple<string,list<u8>>) }
 record packet {
  truth:bool, tiny-s:s8, tiny-u:u8, short-s:s16, short-u:u16,
  int-s:s32, int-u:u32, long-s:s64, long-u:u64, small:f32, wide:f64,
  scalar:char, text:string, rights:rights, category:category, selected:selected,
  nested:list<option<result<tuple<u64,string>,string>>>,
  lookup:map<string,list<option<u64>>>, fixed:list<u16,3>,
  maybe:option<option<bool>>, empty:result,
 }
 export run:async func(value:packet,sequence:u32)->packet;
 export run-alt:async func(value:packet,sequence:u32)->packet;
 export echo:func(value:packet)->packet;
 export zero:async func()->u32;
 export nothing:async func();
 export many:async func(wide:u64,label:string,values:list<option<u32>>)->tuple<u64,string,list<option<u32>>>;
}"#;
const SOURCE: &str = r#"(ns app (:require [suss.async]) (:require-macros [suss.async :refer [future await]]))
(defonce initialized 0)
(def marker (do (set! initialized (inc initialized)) initialized))
(defn run [packet sequence]
 (future (assert (= marker 1)) (assert (<= 0 sequence))
  (await (future (assoc packet :text (str (:text packet) "|run"))))))
(defn run-alt [packet sequence]
 (future (assert (= marker 1)) (assert (<= 0 sequence))
  (await (future (assoc packet :text (str (:text packet) "|alt"))))))
(defn echo [packet] (assoc packet :text (str (:text packet) "|sync")))
(defn zero [] (future (assert (= marker 1)) 42))
(defn nothing [] (future (assert (= marker 1)) nil))
(defn many [wide label values]
 (future (await (future [wide (str label "|many") (conj values [:some 42])]))))"#;
fn text(packet: &Val) -> &str {
    let Val::Record(fields) = packet else {
        panic!("record")
    };
    let Val::String(value) = &fields.iter().find(|(name, _)| name == "text").unwrap().1 else {
        panic!("string")
    };
    value
}
fn tagged(mut packet: Val, suffix: &str) -> Val {
    let value = format!("{}{suffix}", text(&packet));
    let Val::Record(fields) = &mut packet else {
        unreachable!()
    };
    fields
        .iter_mut()
        .find(|(name, _)| name == "text")
        .unwrap()
        .1 = Val::String(value);
    packet
}
#[test]
fn standalone_all_ordinary_values_zero_void_and_distinct_signatures_roundtrip() {
    for profile in ["root", "named", "canonical"] {
        exercise(profile);
    }
}
fn exercise(profile: &str) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("app.sus");
    let wit = directory.path().join("api.wit");
    std::fs::write(&source, SOURCE).unwrap();
    let prefixes: &[&str] = match profile {
        "root" => &[""],
        "named" => &["left", "right"],
        "canonical" => &["test:standalone-shapes/service@1.0.0"],
        _ => unreachable!(),
    };
    let body = WIT
        .split_once("world api {")
        .unwrap()
        .1
        .rsplit_once('}')
        .unwrap()
        .0;
    let selected = if profile == "root" {
        WIT.to_owned()
    } else {
        let exports = if profile == "named" {
            "export left:service; export right:service;"
        } else {
            "export service;"
        };
        format!(
            "package test:standalone-shapes@1.0.0; interface service {{{}}} world api {{{exports}}}",
            body.replace(" export ", " ")
        )
    };
    std::fs::write(&wit, &selected).unwrap();
    let options = AotOptions {
        exports: prefixes
            .iter()
            .flat_map(|prefix| {
                ["run", "run-alt", "echo", "zero", "nothing", "many"]
                    .into_iter()
                    .map(move |name| {
                        let path = if prefix.is_empty() {
                            name.to_owned()
                        } else {
                            format!("{prefix}#{name}")
                        };
                        (path, Symbol::namespaced("app", name))
                    })
            })
            .collect(),
        ..Default::default()
    };
    assert!(options.imports.is_empty() && options.async_imports.is_empty());
    println!(
        "standalone-all-shapes compiler-source-sha256={} async-imports=0",
        suss_compile::compiler_source_sha256()
    );
    let bytes = compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .unwrap();
    artifact(&format!("ordinary-standalone-all-shapes-{profile}"), &bytes);
    let component = Component::new(engine(), &bytes).unwrap();
    assert_eq!(component.component_type().imports(engine()).count(), 0);
    let mut names = component
        .component_type()
        .exports(engine())
        .filter(|(_, ty)| {
            matches!(
                ty.ty,
                wasmtime::component::types::ComponentItem::ComponentFunc(_)
            )
        })
        .map(|(name, _)| name.to_owned())
        .collect::<Vec<_>>();
    names.sort();
    if profile == "root" {
        assert_eq!(names, ["echo", "many", "nothing", "run", "run-alt", "zero"]);
    } else {
        assert!(names.is_empty());
        let mut all = component
            .component_type()
            .exports(engine())
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        all.sort();
        let mut expected = prefixes.to_vec();
        expected.sort();
        assert_eq!(
            all, expected,
            "interface types stay inside their selected bags"
        );
        for (_, item) in component.component_type().exports(engine()) {
            let wasmtime::component::types::ComponentItem::ComponentInstance(instance) = item.ty
            else {
                panic!("interface export")
            };
            let mut functions = Vec::new();
            let mut types = Vec::new();
            for (name, item) in instance.exports(engine()) {
                match item.ty {
                    wasmtime::component::types::ComponentItem::ComponentFunc(_) => {
                        functions.push(name.to_owned())
                    }
                    wasmtime::component::types::ComponentItem::Type(_) => {
                        types.push(name.to_owned())
                    }
                    _ => panic!("unexpected interface member"),
                }
            }
            functions.sort();
            types.sort();
            assert_eq!(
                functions,
                ["echo", "many", "nothing", "run", "run-alt", "zero"]
            );
            assert_eq!(types, ["category", "packet", "rights", "selected"]);
        }
    }
    let mut store = Store::new(engine(), ());
    store.set_fuel(100_000_000).unwrap();
    let instance = match drive(Linker::new(engine()).instantiate_async(&mut store, &component)) {
        Ok(value) => value,
        Err(error) => {
            drop(store);
            panic!("whole failed Store consumed before Rust initialization trace: {error:#}");
        }
    };
    let mut completed = 0;
    let mut failure = None;
    for prefix in prefixes {
        let index = |store: &mut Store<()>, name: &str| {
            let parent = if prefix.is_empty() {
                None
            } else {
                Some(
                    instance
                        .get_export_index(&mut *store, None, prefix)
                        .unwrap(),
                )
            };
            instance
                .get_export_index(store, parent.as_ref(), name)
                .unwrap()
        };
        let i = index(&mut store, "run");
        let run = instance.get_func(&mut store, i).unwrap();
        let i = index(&mut store, "run-alt");
        let alternate = instance.get_func(&mut store, i).unwrap();
        let i = index(&mut store, "echo");
        let echo = instance.get_func(&mut store, i).unwrap();
        let i = index(&mut store, "zero");
        let zero = instance
            .get_typed_func::<(), (u32,)>(&mut store, i)
            .unwrap();
        let i = index(&mut store, "nothing");
        let nothing = instance.get_typed_func::<(), ()>(&mut store, i).unwrap();
        let i = index(&mut store, "many");
        let many = instance
            .get_typed_func::<(u64, String, Vec<Option<u32>>), ((u64, String, Vec<Option<u32>>),)>(
                &mut store, i,
            )
            .unwrap();
        for scope in 0..12 {
            store.set_fuel(100_000_000).unwrap();
            let label = format!("scope{scope}:λ\0🦀𝄞");
            let packet = ordinary_packet(scope, &label);
            for (function, suffix) in [(run, "|run"), (alternate, "|alt"), (echo, "|sync")] {
                let mut result = [Val::Bool(false)];
                let args = if suffix == "|sync" {
                    vec![packet.clone()]
                } else {
                    vec![packet.clone(), Val::U32(scope as u32)]
                };
                if let Err(error) = drive(function.call_async(&mut store, &args, &mut result)) {
                    failure = Some(error);
                    break;
                }
                assert_native(&result[0], &tagged(packet.clone(), suffix));
                completed += 1;
            }
            if failure.is_some() {
                break;
            }
            let wide = [u64::MAX, 9007199254740993, 0][scope % 3];
            let list = vec![None, Some(scope as u32), Some(u32::MAX)];
            match drive(many.call_async(&mut store, (wide, label.clone(), list.clone()))) {
                Ok((actual,)) => {
                    let mut expected = list;
                    expected.push(Some(42));
                    assert_eq!(actual, (wide, format!("{label}|many"), expected));
                    completed += 1;
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            match drive(zero.call_async(&mut store, ())) {
                Ok((actual,)) => {
                    assert_eq!(actual, 42);
                    completed += 1;
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            match drive(nothing.call_async(&mut store, ())) {
                Ok(()) => completed += 1,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            if let Err(error) = drive(store.gc_async(None)) {
                failure = Some(error);
                break;
            }
        }
        if failure.is_some() {
            break;
        }
    }
    drop(store);
    if let Some(error) = failure {
        panic!("whole failed Store consumed; Rust-only all-shapes trace: {error:#}");
    }
    assert_eq!(completed, 72 * prefixes.len());
    println!(
        "ordinary-standalone-all-shapes profile={profile} native-calls={completed} imports=0 exact-wide-values=true independent-native-decode=true"
    );
}
