use suss_compile::portable_session::gc::*;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::{Session, SessionValue};

fn units(session: &mut Session, value: &SessionValue) -> Vec<u16> {
    session
        .inspect(value, |mut store, value| {
            let text = value.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            Ok(text
                .elems(&mut store)?
                .map(|v| v.unwrap_i32() as u16)
                .collect())
        })
        .unwrap()
}
#[test]
fn compiled_macro_prerequisite_quotes_keep_real_identifiers_and_lists_through_gc() {
    let mut session = Session::new_repl().unwrap();
    session
        .eval("(def saved '(hello :app/world (nested \"\\uD800😀\")))")
        .unwrap();
    session.collect().unwrap();
    let name = session.eval("(name (first saved))").unwrap();
    assert_eq!(
        units(&mut session, &name),
        "hello".encode_utf16().collect::<Vec<_>>()
    );
    let keyword = session.eval("(namespace (first (rest saved)))").unwrap();
    assert_eq!(
        units(&mut session, &keyword),
        "app".encode_utf16().collect::<Vec<_>>()
    );
    let string = session
        .eval("(first (rest (first (rest (rest saved)))))")
        .unwrap();
    assert_eq!(units(&mut session, &string), vec![0xd800, 0xd83d, 0xde00]);
}

fn class_id(session: &mut Session, name: &str) -> i64 {
    let value = session.eval(&format!("suss.core/{name}")).unwrap();
    session.collect().unwrap();
    session
        .inspect(&value, |mut store, value| {
            // A type constructor is a universal closure (ADR-0004): code,
            // properties, UID, then its environment, the descriptor.
            let constructor = value.unwrap_anyref().unwrap().rooted_struct(&mut store)?.unwrap();
            let fields = constructor.rooted_fields(&mut store)?;
            assert_eq!(fields.len(), 7, "Class closure layout");
            // Properties, when present: unused, key/value entries, display name.
            if let Some(storage) = fields[1].unwrap_anyref() {
                let storage = storage.rooted_array(&mut store)?.expect("closure properties are an array");
                assert_eq!(storage.len(&store)?, 3, "property entries and source display name");
                let properties = storage
                    .rooted_get(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .rooted_array(&mut store)?
                    .expect("closure property entries are an array");
                assert_eq!(properties.len(&store)? % 2, 0, "key/value property entries");
                // Type constructors are kernel closures, not named source functions.
                // Their unavailable display name remains nil; never interpret it as
                // an anonymous source function or as part of the captured descriptor.
                let source_name_value = storage.rooted_get(&mut store, 2)?;
                assert_eq!(
                    suss_cli::portable_session::sentinel_tag(&mut store, &source_name_value)?
                        .expect("unset constructor source name"),
                    0,
                    "constructor source display name is explicitly unavailable"
                );
            }
            let descriptor = fields[3]
                .unwrap_anyref()
                .unwrap()
                .rooted_struct(&mut store)?
                .unwrap();
            assert_eq!(
                descriptor.fields(&mut store)?.count(),
                6,
                "Descriptor layout"
            );
            Ok(descriptor.rooted_field(&mut store, 0)?.unwrap_i64())
        })
        .unwrap()
}
fn decode(
    store: &mut wasmtime::StoreContextMut<'_, ()>,
    value: &wasmtime::Val,
    classes: &std::collections::BTreeMap<i64, &str>,
    depth: usize,
) -> wasmtime::Result<serde_json::Value> {
    use serde_json::json;
    assert!(depth < 64, "bounded native observation");
    if let Some(sentinel) = suss_cli::portable_session::sentinel_tag(&mut *store, value)? {
        return Ok(match sentinel {
            0 => json!({"tag":"nil"}),
            2 => json!({"tag":"bool","value":false}),
            4 => json!({"tag":"bool","value":true}),
            other => panic!("unknown sentinel {other}"),
        });
    }
    match suss_cli::portable_session::runtime_number(&mut *store, value)? {
        Some(suss_cli::portable_session::RuntimeNumber::Long(value)) => {
            return Ok(json!({"tag":"long","value":value}));
        }
        Some(suss_cli::portable_session::RuntimeNumber::Double(value)) => {
            return Ok(json!({"tag":"f64","bits":format!("{:016x}", value.to_bits())}));
        }
        None => {}
    }
    let value = value.unwrap_anyref().unwrap();
    if let Some(text) = value.rooted_array(&mut *store)? {
        assert!(matches!(
            text.ty(&*store)?.element_type(),
            wasmtime::StorageType::I16
        ));
        return Ok(
            json!({"tag":"string","units":text.elems(&mut *store)?.map(|v|v.unwrap_i32()as u16).collect::<Vec<_>>()}),
        );
    }
    let object = value.rooted_struct(&mut *store)?.expect("known portable object");
    let fields = object.rooted_fields(&mut *store)?;
    assert_eq!(fields.len(), 4, "ABI2 Object layout");
    let descriptor = fields[0]
        .unwrap_anyref()
        .unwrap()
        .rooted_struct(&mut *store)?
        .unwrap();
    let id = descriptor.rooted_field(&mut *store, 0)?.unwrap_i64();
    let kind = classes
        .get(&id)
        .unwrap_or_else(|| panic!("unknown nominal descriptor {id}"));
    let data = fields[1]
        .unwrap_anyref()
        .unwrap()
        .rooted_array(&mut *store)?
        .unwrap();
    let data = data.rooted_elements(&mut *store)?;
    match *kind {
        "Symbol" | "Keyword" => {
            assert_eq!(data.len(), if *kind == "Symbol" { 5 } else { 4 });
            Ok(json!({"tag":if *kind=="Symbol" {"symbol"}else{"keyword"},
                "namespace":decode(store,&data[0],classes,depth+1)?,
                "name":decode(store,&data[1],classes,depth+1)?}))
        }
        "EmptyList" => {
            assert_eq!(data.len(), 1);
            Ok(json!({"tag":"seq","items":[]}))
        }
        "List" => {
            assert_eq!(data.len(), 5);
            let first = decode(store, &data[1], classes, depth + 1)?;
            let tail = decode(store, &data[2], classes, depth + 1)?;
            let mut items = vec![first];
            match tail["tag"].as_str().unwrap() {
                "nil" => {}
                "seq" => items.extend(tail["items"].as_array().unwrap().iter().cloned()),
                tag => panic!("unexpected List tail {tag}"),
            }
            let count = decode(store, &data[3], classes, depth + 1)?;
            assert_eq!(
                count,
                json!({"tag":"long","value":items.len()})
            );
            Ok(json!({"tag":"seq","items":items}))
        }
        other => panic!("unsupported nominal observation {other}"),
    }
}
/// Quoted identifiers behave as JVM Clojure's (#597).
#[test]
fn compiled_macro_prerequisite_quotes_match_jvm_clojure() {
    jvm_oracle::assert_matches_jvm(
        include_str!("../../../tests/oracle/quoted-identifier-cases.json"),
        None,
        &mut Session::new_repl().unwrap(),
    );
}

#[test]
fn compiled_macro_prerequisite_quote_errors_are_located_and_preserve_session_state() {
    use suss_cli::portable_session::SessionError;
    let mut session = Session::new_repl().unwrap();
    session
        .eval("(def keep 'app/original) (def effects 0)")
        .unwrap();
    for source in [
        "(def leaked 99) (quote)",
        "(def leaked 99) (quote x y)",
        "(def leaked 99) (def keep '^42 replacement)",
        "(def leaked 99) (def keep '^42 [1 2])",
        "(def leaked 99) (def keep '^42 {:x 1})",
        "(def leaked 99) (def keep '^42 #{1 2})",
    ] {
        let before = session.stats();
        let Err(SessionError::Compile(error)) = session.eval(source) else {
            panic!("located quote failure: {source}");
        };
        assert!(error.span.start < error.span.end);
        assert_eq!(session.stats(), before);
        assert!(matches!(
            session.eval("leaked"),
            Err(SessionError::Compile(_))
        ));
        let kept = session.eval("(name keep)").unwrap();
        assert_eq!(
            units(&mut session, &kept),
            "original".encode_utf16().collect::<Vec<_>>()
        );
    }
    // Quoted code is data, including invalid callee names and throwing forms.
    session
        .eval("(def data '(do (def effects 99) (throw 31) unresolved))")
        .unwrap();
    let effects = session.eval("effects").unwrap();
    session
        .inspect(&effects, |store, value| {
            assert_eq!(
                suss_cli::portable_session::runtime_number(store, &value)?,
                Some(suss_cli::portable_session::RuntimeNumber::Long(0))
            );
            Ok(())
        })
        .unwrap();
    let retained = session.eval("(first data)").unwrap();
    session.eval("(def data nil) (def keep nil)").unwrap();
    session.collect().unwrap();
    let classes = ["Symbol", "Keyword", "List", "EmptyList"]
        .into_iter()
        .map(|name| (class_id(&mut session, name), name))
        .collect();
    let actual = session
        .inspect(&retained, |mut store, value| {
            decode(&mut store, &value, &classes, 0)
        })
        .unwrap();
    assert_eq!(
        actual,
        serde_json::json!({"tag":"symbol","namespace":{"tag":"nil"},"name":{"tag":"string","units":[100,111]}})
    );
}
