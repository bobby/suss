use crate::portable_session::gc::*;
use super::*;

#[test]
fn native_function_capability_rejects_forged_metadata_capabilities() {
    let mut target = Session::new_macro().unwrap();
    let original = target.eval("(with-meta (fn [] 42) {:tag :kept})").unwrap();
    let cap_type = StructType::new(
        &target.engine,
        [FieldType::new(
            Mutability::Const,
            StorageType::ValType(ValType::EXTERNREF),
        )],
    )
    .unwrap();
    let forged = {
        let mut roots = RootScope::new(&mut target.store);
        let object = original
            .object()
            .unwrap()
            .to_rooted(&mut roots)
            .rooted_struct(&mut roots)
            .unwrap()
            .unwrap();
        let mut fields = object.rooted_fields(&mut roots).unwrap();
        let external = ExternRef::new(&mut roots, "not a native endpoint").unwrap();
        let allocator = StructRefPre::new(&mut roots, cap_type);
        let cap = StructRef::new(&mut roots, &allocator, &[Val::ExternRef(Some(external))])
            .unwrap()
            .to_anyref();
        fields[2] = Val::from(cap);
        let ty = object.ty(&roots).unwrap();
        let allocator = StructRefPre::new(&mut roots, ty);
        let object = StructRef::new(&mut roots, &allocator, &fields).unwrap();
        own(
            &mut roots,
            Val::from(object.to_anyref()),
            target.identity,
            &target.handles,
        )
        .unwrap()
    };
    let hash = target.eval("(fn [f] (hash f))").unwrap();
    let error = target.invoke(&hash, &[&forged]).unwrap_err();
    assert!(
        matches!(error, SessionError::Language(_)),
        "a matching private GC shape without authenticated host data must remain invalid: {error}"
    );
    assert!(target.eval("(+ 40 2)").is_ok());
}

#[test]
fn native_function_capability_preserves_identity_across_import_scopes() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    for expression in [
        "(fn [] 42)",
        "(with-meta (fn [] 42) {:tag :kept})",
        "(with-meta (fn [] 42) {})",
    ] {
        let original = source.eval(expression).unwrap();
        let first = target
            .import_value(source.export_value(&original).unwrap())
            .unwrap();
        let second = target
            .import_value(source.export_value(&original).unwrap())
            .unwrap();
        let other = source.eval(expression).unwrap();
        let other = target
            .import_value(source.export_value(&other).unwrap())
            .unwrap();
        let identity = target
            .eval("(fn [a b] (and (identical? a b) (= a b) (= (hash a) (hash b)) (identical? (meta a) (meta b))))")
            .unwrap();
        for _ in 0..2 {
            let result = target
                .invoke(&identity, &[&first, &second])
                .unwrap_or_else(|error| {
                    panic!(
                        "{expression}: {}",
                        crate::portable_repl::error_display(&mut target, &error)
                    )
                });
            assert_eq!(
                target
                    .inspect(&result, |mut store, value| sentinel_tag(&mut store, &value))
                    .unwrap(),
                Some(runtime_abi::TRUE as u32),
                "the same actual source function must preserve identity and hash across requests: {expression}"
            );
            let result = target.invoke(&identity, &[&first, &other]).unwrap();
            assert_eq!(
                target
                    .inspect(&result, |mut store, value| sentinel_tag(&mut store, &value))
                    .unwrap(),
                Some(runtime_abi::FALSE as u32),
                "distinct functions must remain distinct: {expression}"
            );
            source.collect().unwrap();
            target.collect().unwrap();
        }
        let returned = source
            .import_value(target.export_value(&first).unwrap())
            .unwrap();
        let identity = source.eval("(fn [a b] (identical? a b))").unwrap();
        let result = source.invoke(&identity, &[&original, &returned]).unwrap();
        assert_eq!(
            source
                .inspect(&result, |mut store, value| sentinel_tag(&mut store, &value))
                .unwrap(),
            Some(runtime_abi::TRUE as u32),
            "return transport must recover the exact source root"
        );
    }
}

#[test]
fn native_scalar_exports_fit_a_small_budget_without_changing_categories_or_units() {
    use crate::portable::hir::Literal;
    let cases = vec![Literal::Nil, Literal::Bool(false), Literal::Bool(true),
        Literal::Long(i64::MIN), Literal::Long(i64::MAX), Literal::Long(42),
        Literal::Number(1.25), Literal::Number(-0.0), Literal::Number(f64::INFINITY),
        Literal::Number(f64::NEG_INFINITY), Literal::Number(f64::NAN),
        Literal::String(vec![]), Literal::String(vec![0xd800, 0, 0xdc00, 0xffff])];
    for mut source in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        for literal in &cases {
            source.set_operation_fuel(crate::portable::DEFAULT_OPERATION_FUEL);
            let value = source.data_scalar(literal).unwrap();
            source.collect().unwrap();
            source.set_operation_fuel(256);
            let Transfer::Data(form) = source.export_value(&value).unwrap() else {
                panic!("a scalar must not gain a native identity capability")
            };
            assert!(form.metadata.is_empty());
            match (&form.kind, literal) {
                (Kind::Nil, Literal::Nil) => {},
                (Kind::Bool(actual), Literal::Bool(expected)) => assert_eq!(actual, expected),
                (Kind::Long(actual), Literal::Long(expected)) => assert_eq!(actual, expected),
                (Kind::Number(actual), Literal::Number(expected)) => assert_eq!(actual.to_bits(), expected.to_bits()),
                (Kind::String(actual), Literal::String(expected)) => assert_eq!(actual, expected),
                other => panic!("scalar transport changed category: {other:?}"),
            }
        }
    }
}

#[test]
fn native_transport_uid_collisions_preserve_distinct_functions_and_repeated_aliases() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let left = source.eval("(def left (fn [] 1)) left").unwrap();
    let right = source.eval("(def right (fn [] 2)) right").unwrap();
    let _retained = source.export_value(&left).unwrap();
    // Deliberately collide the private UID. It may narrow an index lookup,
    // but it must never authenticate a different function object.
    {
        let mut roots = RootScope::new(&mut source.store);
        let a = left.object().unwrap().to_rooted(&mut roots).rooted_struct(&mut roots).unwrap().unwrap();
        let b = right.object().unwrap().to_rooted(&mut roots).rooted_struct(&mut roots).unwrap().unwrap();
        let uid = a.rooted_field(&mut roots, runtime_abi::CLOSURE_UID as usize).unwrap();
        b.set_field(&mut roots, runtime_abi::CLOSURE_UID as usize, uid).unwrap();
    }
    let original = source.eval("[left right left]").unwrap();
    let imported = target.import_value(source.export_value(&original).unwrap()).unwrap();
    let inspect = target.eval("(fn [v] (if (and (not (identical? (nth v 0) (nth v 1))) (identical? (nth v 0) (nth v 2)) (= 1 ((nth v 0))) (= 2 ((nth v 1)))) 42 -1))").unwrap();
    for _ in 0..2 {
        source.collect().unwrap();
        target.collect().unwrap();
        let result = super::super::super::suspended::scope(&mut source, || target.invoke(&inspect, &[&imported])).unwrap();
        assert_eq!(target.inspect(&result, |mut store, value| runtime_number(&mut store, &value)).unwrap(), Some(RuntimeNumber::Long(42)));
    }
    let returned = source.import_value(target.export_value(&imported).unwrap()).unwrap();
    assert!(source.identical_values(&original, &returned).unwrap());
}

#[test]
fn native_function_capability_nested_immutable_aliases_keep_real_roots() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let maker = source.eval(
        "(def immutable-maker (let [v (with-meta [42] {:tag :kept})] (fn [] v))) immutable-maker"
    ).unwrap();
    let original = source.eval(
        "(with-meta (fn [] 1) {:item (immutable-maker) :again (immutable-maker)})"
    ).unwrap();
    let inspect = target.eval(
        "(fn [f maker] (let [m (meta f) a (:item m) b (:again m) returned (maker)] (if (and (identical? a b) (identical? a returned) (identical? (meta a) (meta returned)) (= a returned)) 42 -1)))"
    ).unwrap();
    let read = target.eval("(fn [f] (:item (meta f)))").unwrap();
    let compiler_sizes = |session: &Session| {
        let compiler = registry_lock(&session.compiler);
        (compiler.cells.len(), compiler.native_function_cells.len())
    };
    let before = (compiler_sizes(&source), compiler_sizes(&target));
    let imported = target.import_value(source.export_value(&original).unwrap()).unwrap();
    let imported_maker = target.import_value(source.export_value(&maker).unwrap()).unwrap();
    for _ in 0..2 {
        source.collect().unwrap();
        target.collect().unwrap();
        let result = super::super::super::suspended::scope(&mut source, || {
            target.invoke(&inspect, &[&imported, &imported_maker])
        }).unwrap();
        assert_eq!(
            target.inspect(&result, |mut store, value| runtime_number(&mut store, &value)).unwrap(),
            Some(RuntimeNumber::Long(42)),
            "metadata aliases and a real callback return must retain the same immutable object and metadata"
        );
    }
    assert_eq!((compiler_sizes(&source), compiler_sizes(&target)), before);
    let returned = target.invoke(&read, &[&imported]).unwrap();
    let restored = source.import_value(target.export_value(&returned).unwrap()).unwrap();
    let actual = source.invoke(&maker, &[]).unwrap();
    assert!(source.identical_values(&restored, &actual).unwrap(),
        "return to the source must unwrap the exact immutable object");
    let endpoint = target.native_value_endpoint(&imported).unwrap().unwrap();
    let weak = Arc::downgrade(&endpoint);
    let NativeKind::Function { metadata: Some(Transfer::Native(metadata)) } = &endpoint.kind else {
        panic!("actual metadata endpoint");
    };
    let metadata = Arc::downgrade(metadata);
    let nested = Arc::downgrade(&target.native_value_endpoint(&returned).unwrap().unwrap());
    drop(endpoint);
    drop(original);
    drop(imported);
    drop(returned);
    source.collect().unwrap();
    target.collect().unwrap();
    assert!(weak.upgrade().is_none());
    assert!(metadata.upgrade().is_none());
    assert!(nested.upgrade().is_none(),
        "scoped immutable roots must not become a persistent compiler cache");
}

#[test]
fn native_function_capability_nested_metadata_uses_scoped_roots() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval(
        "(let [counter (atom 41) g (fn [] (swap! counter inc))] (with-meta (fn [] 1) {:callback g :again g}))"
    ).unwrap();
    let inspect = target.eval(
        "(fn [a b] (let [g (:callback (meta a)) h (:again (meta b))] (if (and (identical? (meta a) (meta b)) (identical? g h) (= (hash g) (hash h))) (g) -1)))"
    ).unwrap();
    let compiler_sizes = |session: &Session| {
        let compiler = registry_lock(&session.compiler);
        (compiler.cells.len(), compiler.native_function_cells.len())
    };
    let source_before = compiler_sizes(&source);
    let target_before = compiler_sizes(&target);
    let first = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let second = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    assert_eq!(
        compiler_sizes(&source),
        source_before,
        "transport must not retain nested source roots in the compiler constant pool"
    );
    assert_eq!(
        compiler_sizes(&target),
        target_before,
        "destination transport constants must remain scoped"
    );
    for expected in [42, 43] {
        source.collect().unwrap();
        target.collect().unwrap();
        let result = super::super::super::suspended::scope(&mut source, || {
            target.invoke(&inspect, &[&first, &second])
        })
        .unwrap();
        assert_eq!(
            target
                .inspect(&result, |mut store, value| runtime_number(
                    &mut store, &value
                ))
                .unwrap(),
            Some(RuntimeNumber::Long(expected))
        );
    }
    let endpoint = target.native_value_endpoint(&first).unwrap().unwrap();
    let function = Arc::downgrade(&endpoint);
    let NativeKind::Function {
        metadata: Some(Transfer::Native(metadata)),
    } = &endpoint.kind
    else {
        panic!("actual metadata endpoint");
    };
    let NativeKind::Materialized { constants, .. } = &metadata.kind else {
        panic!("materialized metadata");
    };
    let nested: Vec<_> = constants
        .values()
        .filter_map(|value| match value {
            Transfer::Native(endpoint) => Some(Arc::downgrade(endpoint)),
            _ => None,
        })
        .collect();
    assert_eq!(
        nested.len(),
        1,
        "repeated nested function aliases share one transport root"
    );
    let metadata = Arc::downgrade(metadata);
    drop(endpoint);
    drop(original);
    drop(first);
    drop(second);
    target.collect().unwrap();
    source.collect().unwrap();
    assert!(function.upgrade().is_none());
    assert!(
        metadata.upgrade().is_none(),
        "nested transport must not become a persistent metadata root"
    );
    // The compiled `(g)` call above has a normal #378 last-callee cache.
    // Its latest callee remains an independent owner after the transport
    // bundle is gone. Replacing that callee must release the old endpoint;
    // transport must not create another persistent per-value owner.
    assert!(nested.iter().all(|root| root.upgrade().is_some()));
    let replacement = target
        .eval("(let [g (fn [] 0)] (with-meta (fn [] 1) {:callback g :again g}))")
        .unwrap();
    let value = target
        .invoke(&inspect, &[&replacement, &replacement])
        .unwrap();
    assert_eq!(
        target
            .inspect(&value, |mut store, value| runtime_number(
                &mut store, &value
            ))
            .unwrap(),
        Some(RuntimeNumber::Long(0))
    );
    target.collect().unwrap();
    source.collect().unwrap();
    assert!(
        nested.into_iter().all(|root| root.upgrade().is_none()),
        "replacing the independent last-callee cache must release every old nested endpoint"
    );
    let opaque = source
        .eval("(with-meta (fn [] 1) {:opaque (atom 42)})")
        .unwrap();
    assert!(
        source.export_value(&opaque).is_err(),
        "nested opaque mutable data must retain its existing rejection"
    );
}

#[test]
fn native_function_capability_live_var_namespace_and_state_keep_real_owners_without_public_eval_binding() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval("(def live-forwarded-var 11)").unwrap();
    let callback = source.eval(
        "(fn [] (binding [*ns* (:ns (meta #'live-forwarded-var))] (suss.bootstrap/evaluate-form '(def live-forwarded-var 42))))"
    ).unwrap();
    let read = target.eval(
        "(fn [v f] (let [before @v ns (:ns (meta v))] (f) (binding [*ns* ns] (alias 'live-forwarded-alias 'user)) (if (and (var? v) (= before 11) (= @v 42) (not (.isMacro v)) (identical? (meta v) (meta v)) (identical? ns (:ns (meta v))) (= 'user (ns-name ns))) 42 -1)))"
    ).unwrap();
    let imported = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let callback = target
        .import_value(source.export_value(&callback).unwrap())
        .unwrap();
    source.collect().unwrap();
    target.collect().unwrap();
    let result = super::super::super::suspended::scope(&mut source, || {
        target.invoke(&read, &[&imported, &callback])
    })
    .unwrap_or_else(|error| {
        panic!(
            "{}",
            crate::portable_repl::error_display(&mut target, &error)
        )
    });
    assert_eq!(
        target
            .inspect(&result, |mut store, value| runtime_number(
                &mut store, &value
            ))
            .unwrap(),
        Some(RuntimeNumber::Long(42))
    );
    let alias = source
        .eval("(contains? (ns-aliases *ns*) 'live-forwarded-alias)")
        .unwrap();
    assert_eq!(
        source
            .inspect(&alias, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32),
        "namespace writes must reach the actual original state array"
    );
    let returned = source
        .import_value(target.export_value(&imported).unwrap())
        .unwrap();
    let same = source.eval("(fn [a b] (identical? a b))").unwrap();
    let same = source.invoke(&same, &[&original, &returned]).unwrap();
    assert_eq!(
        source
            .inspect(&same, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32),
        "return transport must unwrap the exact original Var"
    );
}

#[test]
fn native_function_capability_live_arrays_copy_clone_and_retire_without_fake_storage() {
    fn runtime(
        target: &mut Session,
        name: &str,
        values: &[&SessionValue],
    ) -> Result<SessionValue, SessionError> {
        target.budget()?;
        target.check_data_input_owners(values)?;
        let mut roots = RootScope::new(&mut target.store);
        let params = values
            .iter()
            .map(|value| value.val(&mut roots.as_context_mut()))
            .collect::<Vec<_>>();
        let function = target.runtime.get_func(&mut roots, name).unwrap();
        call(
            &mut roots,
            target.runtime,
            function,
            &params,
            target.identity,
            &target.handles,
        )
    }
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval("(object-array [11 22 33 44])").unwrap();
    let first = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let second = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let same = target
        .eval("(fn [a b] (and (identical? a b) (= 4 (alength a)) (= 11 (aget a 0))))")
        .unwrap();
    let same = super::super::super::suspended::scope(&mut source, || {
        target.invoke(&same, &[&first, &second])
    })
    .unwrap();
    assert_eq!(
        target
            .inspect(&same, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32)
    );
    let hinted = target.eval("(fn [^objects a] (let [before (aget ^objects a 0)] (aset ^objects a 0 before) before))").unwrap();
    let hinted = super::super::super::suspended::scope(&mut source, || {
        target.invoke(&hinted, &[&first])
    })
    .unwrap();
    assert_eq!(
        target
            .inspect(&hinted, |mut store, value| runtime_number(
                &mut store, &value
            ))
            .unwrap(),
        Some(RuntimeNumber::Long(11))
    );
    let elements = super::super::super::suspended::scope(&mut source, || {
        runtime(&mut target, "object-array-elements", &[&first])
    })
    .unwrap();
    target
        .inspect(&elements, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            assert_eq!(array.len(&store)?, 4);
            for (i, expected) in [11, 22, 33, 44].into_iter().enumerate() {
                let value = array.rooted_get(&mut store, i as u32)?;
                assert_eq!(
                    runtime_number(&mut store, &value)?,
                    Some(RuntimeNumber::Long(expected))
                );
            }
            Ok(())
        })
        .unwrap();
    let clone = super::super::super::suspended::scope(&mut source, || {
        runtime(&mut target, "packed-array-clone", &[&first])
    })
    .unwrap();
    let zero = target
        .data_scalar(&crate::portable::hir::Literal::Long(0))
        .unwrap();
    let one = target
        .data_scalar(&crate::portable::hir::Literal::Long(1))
        .unwrap();
    let three = target
        .data_scalar(&crate::portable::hir::Literal::Long(3))
        .unwrap();
    let four = target
        .data_scalar(&crate::portable::hir::Literal::Long(4))
        .unwrap();
    let changed = target
        .data_scalar(&crate::portable::hir::Literal::Long(99))
        .unwrap();
    super::super::super::suspended::scope(&mut source, || {
        runtime(&mut target, "packed-array-set", &[&clone, &zero, &changed])
    })
    .unwrap();
    super::super::super::suspended::scope(&mut source, || {
        runtime(
            &mut target,
            "packed-array-copy",
            &[&first, &zero, &second, &one, &three],
        )
    })
    .unwrap();
    let verify = target.eval("(fn [a b] (and (not (identical? a b)) (= 11 (aget a 0)) (= 11 (aget a 1)) (= 22 (aget a 2)) (= 33 (aget a 3)) (= 99 (aget b 0)) (= 22 (aget b 1))))").unwrap();
    for _ in 0..2 {
        source.collect().unwrap();
        target.collect().unwrap();
        let valid = super::super::super::suspended::scope(&mut source, || {
            target.invoke(&verify, &[&first, &clone])
        })
        .unwrap();
        assert_eq!(
            target
                .inspect(&valid, |mut store, value| sentinel_tag(&mut store, &value))
                .unwrap(),
            Some(runtime_abi::TRUE as u32)
        );
    }
    let error = super::super::super::suspended::scope(&mut source, || {
        runtime(
            &mut target,
            "packed-array-copy",
            &[&first, &four, &clone, &zero, &one],
        )
    })
    .unwrap_err();
    assert!(
        matches!(&error, SessionError::Trap(error) if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::ArrayOutOfBounds))
    );
    let valid = super::super::super::suspended::scope(&mut source, || {
        target.invoke(&verify, &[&first, &clone])
    })
    .unwrap();
    assert_eq!(
        target
            .inspect(&valid, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32),
        "invalid copy ranges must not write a prefix"
    );
    let returned = source
        .import_value(target.export_value(&first).unwrap())
        .unwrap();
    let same = source.eval("(fn [a b] (identical? a b))").unwrap();
    let same = source.invoke(&same, &[&original, &returned]).unwrap();
    assert_eq!(
        source
            .inspect(&same, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32)
    );
    source.reset().unwrap();
    let error = super::super::super::suspended::scope(&mut source, || {
        runtime(&mut target, "packed-array-get", &[&first, &zero])
    })
    .unwrap_err();
    assert!(crate::portable_repl::error_display(&mut target, &error).contains("retired"));
    assert!(target.eval("(+ 40 2)").is_ok());
}

#[test]
fn native_function_capability_transport_reader_does_not_recapture_its_root() {
    let mut source = Session::new_repl().unwrap();
    let value = source.eval("#'identity").unwrap();
    let state = source.value_state().unwrap();
    let bridge = state.bridge(&mut source).unwrap();
    let runtime = source.runtime;
    let closure_test = runtime
        .get_func(&mut source.store, "closure-value-test")
        .unwrap();
    let class_test = runtime
        .get_func(&mut source.store, "class-value-is")
        .unwrap();
    let instance_test = runtime
        .get_func(&mut source.store, "object-instance")
        .unwrap();
    let identity_test = runtime
        .get_func(&mut source.store, "native-identical-test")
        .unwrap();
    let var_class = registry_lock(&state.var_class).clone().unwrap();
    let unbound_class = registry_lock(&state.unbound_class).clone().unwrap();
    let meta_fn_class = registry_lock(&state.meta_fn_class).clone().unwrap();
    let namespace_class = registry_lock(&state.namespace)
        .as_ref()
        .unwrap()
        .namespace
        .clone();
    let array_test = source
        .runtime
        .get_func(&mut source.store, "object-array-test")
        .unwrap();
    let owner = source.identity;
    let result = bridge.read_transport(
        &mut source,
        &value,
        owner,
        closure_test,
        class_test,
        instance_test,
        identity_test,
        var_class,
        unbound_class,
        meta_fn_class,
        namespace_class,
        array_test,
    );
    assert!(
        matches!(result, Err(SessionError::Compile(_))),
        "an opaque root must not recursively capture/re-export itself"
    );
    assert!(source.eval("(+ 40 2)").is_ok());
}

#[test]
fn native_function_capability_scoped_tokens_require_actual_destination_roots() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let foreign = source.eval("(fn [] 42)").unwrap();
    let owner = source.identity;
    let form = Form {
        span: 0..0,
        metadata: vec![],
        kind: Kind::NativeConstant { owner, index: 1 },
    };
    let bridge = target.value_state().unwrap().bridge(&mut target).unwrap();
    let values = BTreeMap::from([(1, foreign)]);
    assert!(matches!(
        bridge.quote_transport_ref(&mut target, &form, owner, &values),
        Err(SessionError::ForeignValue)
    ));
    assert!(matches!(
        bridge.quote_transport_ref(&mut target, &form, owner + 1, &values),
        Err(SessionError::Compile(_))
    ));
    assert!(matches!(
        bridge.quote_transport_ref(&mut target, &form, owner, &BTreeMap::new()),
        Err(SessionError::Compile(_))
    ));
    assert!(target.eval("(+ 40 2)").is_ok());
}

#[test]
fn native_function_capability_metadata_lifetime_does_not_retain_its_function() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval("(with-meta (fn [] 42) {:tag :kept})").unwrap();
    let proxy = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let endpoint = target.native_value_endpoint(&proxy).unwrap().unwrap();
    let function = Arc::downgrade(&endpoint);
    drop(endpoint);
    let get_meta = target.eval("(fn [f] (meta f))").unwrap();
    let metadata = target.invoke(&get_meta, &[&proxy]).unwrap();
    let endpoint = target.native_value_endpoint(&metadata).unwrap().unwrap();
    let data = Arc::downgrade(&endpoint);
    drop(endpoint);
    drop(original);
    drop(proxy);
    target.collect().unwrap();
    source.collect().unwrap();
    assert!(
        function.upgrade().is_none(),
        "retained metadata must not retain the function endpoint"
    );
    assert!(
        data.upgrade().is_some(),
        "the actual metadata still owns its source endpoint"
    );
    drop(metadata);
    target.collect().unwrap();
    source.collect().unwrap();
    assert!(
        data.upgrade().is_none(),
        "metadata endpoints must not become permanent roots"
    );
}

#[test]
fn native_function_capability_calls_real_captures_and_releases_source_roots_after_gc() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source
        .eval("(let [counter (atom 41)] (fn [] (swap! counter inc)))")
        .unwrap();
    assert!(matches!(
        target.invoke(&original, &[]),
        Err(SessionError::ForeignValue)
    ));
    let transfer = source.export_value(&original).unwrap();
    let proxy = target.import_value(transfer).unwrap();
    let endpoint = target.native_value_endpoint(&proxy).unwrap().unwrap();
    let weak = Arc::downgrade(&endpoint);
    drop(endpoint);
    drop(original);
    source.collect().unwrap();
    target.collect().unwrap();
    for required in [42, 43] {
        let value = super::super::super::suspended::scope(&mut source, || {
            target.invoke_callable(&proxy, &[])
        })
        .unwrap();
        assert_eq!(
            target
                .inspect(&value, |mut store, value| runtime_number(
                    &mut store, &value
                ))
                .unwrap(),
            Some(RuntimeNumber::Long(required))
        );
        source.collect().unwrap();
        target.collect().unwrap();
    }
    assert!(weak.upgrade().is_some());
    drop(proxy);
    target.collect().unwrap();
    source.collect().unwrap();
    assert!(
        weak.upgrade().is_none(),
        "a per-function native callback or permanent import cache must not retain an unreachable capability"
    );
}

#[test]
fn native_function_capability_rejects_a_retired_source_before_touching_its_gc_root() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval("(fn [] 42)").unwrap();
    let transfer = source.export_value(&original).unwrap();
    let proxy = target.import_value(transfer).unwrap();
    drop(original);
    source.reset().unwrap();
    let error = super::super::super::suspended::scope(&mut source, || {
        target.invoke_callable(&proxy, &[])
    })
    .unwrap_err();
    let message = crate::portable_repl::error_display(&mut target, &error);
    assert!(message.contains("retired"), "{message}");
    let value = target.eval("42").unwrap();
    assert_eq!(
        target
            .inspect(&value, |mut store, value| runtime_number(
                &mut store, &value
            ))
            .unwrap(),
        Some(RuntimeNumber::Long(42))
    );
}

#[test]
fn native_function_capability_live_var_namespace_and_state_keep_real_owners() {
    let mut source = Session::new_repl().unwrap();
    let mut target = Session::new_macro().unwrap();
    let original = source.eval("(def live-forwarded-var 11)").unwrap();
    let callback = source.eval(
        "(fn [] (binding [*ns* (:ns (meta #'live-forwarded-var))] (eval '(def live-forwarded-var 42))))"
    ).unwrap();
    let read = target.eval(
        "(fn [v f] (let [before @v ns (:ns (meta v))] (f) (binding [*ns* ns] (alias 'live-forwarded-alias 'user)) (if (and (var? v) (= before 11) (= @v 42) (not (.isMacro v)) (identical? (meta v) (meta v)) (identical? ns (:ns (meta v))) (= 'user (ns-name ns))) 42 -1)))"
    ).unwrap();
    let imported = target
        .import_value(source.export_value(&original).unwrap())
        .unwrap();
    let callback = target
        .import_value(source.export_value(&callback).unwrap())
        .unwrap();
    source.collect().unwrap();
    target.collect().unwrap();
    let result = super::super::super::suspended::scope(&mut source, || {
        target.invoke(&read, &[&imported, &callback])
    })
    .unwrap_or_else(|error| {
        panic!(
            "{}",
            crate::portable_repl::error_display(&mut target, &error)
        )
    });
    assert_eq!(
        target
            .inspect(&result, |mut store, value| runtime_number(
                &mut store, &value
            ))
            .unwrap(),
        Some(RuntimeNumber::Long(42))
    );
    let alias = source
        .eval("(contains? (ns-aliases *ns*) 'live-forwarded-alias)")
        .unwrap();
    assert_eq!(
        source
            .inspect(&alias, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32),
        "namespace writes must reach the actual original state array"
    );
    let returned = source
        .import_value(target.export_value(&imported).unwrap())
        .unwrap();
    let same = source.eval("(fn [a b] (identical? a b))").unwrap();
    let same = source.invoke(&same, &[&original, &returned]).unwrap();
    assert_eq!(
        source
            .inspect(&same, |mut store, value| sentinel_tag(&mut store, &value))
            .unwrap(),
        Some(runtime_abi::TRUE as u32),
        "return transport must unwrap the exact original Var"
    );
}
