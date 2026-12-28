//! Reader scalars: their printed values against JVM Clojure, and their
//! transfer into the runtime through production ABI intrinsics.
use suss_compile::portable_session::gc::*;
use suss_test_support as support;
#[path = "../../suss-cli/tests/support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_compile::{portable_session::Session, runtime_abi};
use suss_reader::forms::{Kind, read_forms};
use wasmtime::{Instance, Module, Store, Val};

/// Number and string literals read and print as JVM Clojure's in both
/// phases (#597).
#[test]
fn portable_reader_scalars_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/reader-cases.json"),
            None,
            &mut session,
        );
    }
}

#[test]
fn portable_reader_scalars_transfer_losslessly_into_shared_runtime() {
    let engine = support::engine();
    let bytes = runtime_abi::module();
    runtime_abi::verify_artifact(&bytes, &runtime_abi::Manifest::default()).unwrap();
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let runtime = Instance::new(&mut store, &module, &[]).unwrap();
    let boxed = runtime.get_func(&mut store, "number-box").unwrap();
    for (source, expected) in [
        ("9007199254740993.0", 9007199254740992.0f64),
        ("-0.0", -0.0),
        ("1e3", 1000.0),
        ("##Inf", f64::INFINITY),
        ("##-Inf", f64::NEG_INFINITY),
    ] {
        let forms = read_forms(source).unwrap();
        let Kind::Number(value) = &forms[0].kind else {
            panic!("expected ordinary number")
        };
        let mut result = [Val::null_any_ref()];
        boxed
            .call_rooted(&mut store, &[Val::F64(value.to_bits())], &mut result)
            .unwrap();
        store.gc(None).unwrap();
        let Val::AnyRef(Some(reference)) = &result[0] else {
            panic!("expected boxed number")
        };
        let object = reference.rooted_struct(&mut store).unwrap().unwrap();
        let fields: Vec<_> = object.rooted_fields(&mut store).unwrap();
        assert!(matches!(fields.as_slice(), [Val::F64(bits)] if *bits == expected.to_bits()));
    }
    let source = r#""\uD800\u0000😀\uFFFF""#;
    let forms = read_forms(source).unwrap();
    let Kind::String(units) = &forms[0].kind else {
        panic!("expected UTF-16 string")
    };
    assert_eq!(units, &[0xd800, 0, 0xd83d, 0xde00, 0xffff]);
    let new = runtime.get_func(&mut store, "string-new").unwrap();
    let set = runtime.get_func(&mut store, "string-set-unit").unwrap();
    let mut string = [Val::null_any_ref()];
    new.call_rooted(&mut store, &[Val::I32(units.len() as i32)], &mut string)
        .unwrap();
    for (index, unit) in units.iter().enumerate() {
        let mut accepted = [Val::I32(0)];
        set.call_rooted(
            &mut store,
            &[
                string[0].clone(),
                Val::I32(index as i32),
                Val::I32(i32::from(*unit)),
            ],
            &mut accepted,
        )
        .unwrap();
        assert_eq!(accepted[0].i32(), Some(1));
    }
    store.gc(None).unwrap();
    let Val::AnyRef(Some(reference)) = &string[0] else {
        panic!("expected GC string")
    };
    let array = reference.rooted_array(&mut store).unwrap().unwrap();
    assert_eq!(array.len(&store).unwrap(), units.len() as u32);
    for (index, expected) in units.iter().enumerate() {
        assert_eq!(
            array.rooted_get(&mut store, index as u32).unwrap().i32(),
            Some(i32::from(*expected))
        );
    }
}
