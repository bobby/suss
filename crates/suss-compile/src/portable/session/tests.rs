use super::*;
#[test]
fn namespace_local_macros_roll_back_on_real_link_failure() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("app.sus"),
        "(ns app) (defmacro answer [] 17) (def value (answer))").unwrap();
    let mut session = Session::new_repl_with_options(SessionOptions {
        source_paths: vec![root.path().to_owned()], ..SessionOptions::default()
    }).unwrap();
    let mut macros = crate::portable_macros::CompiledMacros::new().unwrap();
    session.eval("(def keep 41)").unwrap();
    let before = session.stats();
    // Artifacts remain valid and keep their original verified identities.
    // Only the test Store's linker loses its physical imports, so failure
    // occurs during actual instantiation, after declaration preparation.
    let empty = Linker::new(&session.engine);
    let old = std::mem::replace(&mut registry_lock(&session.compiler).linker, empty);
    let result = session.load_namespace_with_macros("app", &mut macros);
    registry_lock(&session.compiler).linker = old;
    let error = result.unwrap_err();
    assert!(format!("{error:?}").contains("unknown import"), "{error:?}");
    assert_eq!(session.stats(), before);
    assert_eq!(session.current_namespace(), "user");
    assert!(session.eval_with_macros("(app/answer)", &mut macros).is_err());
    assert!(session.eval("app/value").is_err());
    let keep = session.eval("keep").unwrap();
    assert_eq!(crate::portable_repl::display(&mut session, &keep).unwrap(), "41");
    session.load_namespace_with_macros("app", &mut macros).unwrap();
    let answer = session.eval_with_macros("[app/value (app/answer)]", &mut macros).unwrap();
    assert_eq!(crate::portable_repl::display(&mut session, &answer).unwrap(), "[17 17]");
}
fn legacy_construct(
    session: &mut Session,
    class: &SessionValue,
    arguments: &[&SessionValue],
) -> Result<SessionValue, SessionError> {
    session.check(class)?;
    session.budget()?;
    // Apply the same input-validation policy to isolate guest route costs.
    session.check_data_input_owners(arguments)?;
    let constructor = {
        let mut scope = RootScope::new(&mut session.store);
        let function = session
            .runtime
            .get_func(&mut scope, "constructor-descriptor")
            .expect("shared runtime class descriptor");
        let value = Val::AnyRef(class.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        let descriptor = call(
            &mut scope,
            session.runtime,
            function,
            &[value],
            session.identity,
            &session.handles,
        )?;
        let function = session
            .runtime
            .get_func(&mut scope, "source-constructor-new")
            .expect("shared runtime source constructor");
        let value = Val::AnyRef(descriptor.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        call(
            &mut scope,
            session.runtime,
            function,
            &[value],
            session.identity,
            &session.handles,
        )?
    };
    session.invoke(&constructor, arguments)
}

fn constructor_runtime_call(
    session: &mut Session,
    name: &str,
    values: &[&SessionValue],
) -> SessionValue {
    session.budget().unwrap();
    let mut scope = RootScope::new(&mut session.store);
    let arguments: Vec<_> = values
        .iter()
        .map(|value| Val::AnyRef(value.value.as_ref().map(|value| value.to_rooted(&mut scope))))
        .collect();
    let function = session.runtime.get_func(&mut scope, name).unwrap();
    call(
        &mut scope,
        session.runtime,
        function,
        &arguments,
        session.identity,
        &session.handles,
    )
    .unwrap()
}
#[test]
fn compiler_data_constructor_plan_preserves_argument_buffer_and_reads_live_schema() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval("(deftype ConstructorBufferProbe [a c b])")
            .unwrap();
        let class = session.eval("ConstructorBufferProbe").unwrap();
        let descriptor = session.data_descriptor(&class, true).unwrap();
        let plan =
            constructor_runtime_call(&mut session, "source-constructor-plan", &[&descriptor]);
        let mut arguments = Vec::new();
        for number in [7.0, 11.0, 99.0] {
            arguments.push(
                session
                    .data_scalar(&portable::hir::Literal::Number(number))
                    .unwrap(),
            );
        }
        let buffer = {
            session.budget().unwrap();
            let mut scope = RootScope::new(&mut session.store);
            let function = session.runtime.get_func(&mut scope, "args-new").unwrap();
            call(
                &mut scope,
                session.runtime,
                function,
                &[Val::I32(3)],
                session.identity,
                &session.handles,
            )
            .unwrap()
        };
        session
            .inspect(&buffer, |mut store, value| {
                let array = value.unwrap_anyref().unwrap().as_array(&store)?.unwrap();
                for (index, argument) in arguments.iter().enumerate() {
                    let argument = argument.object().unwrap().to_rooted(&mut store);
                    array.set(&mut store, index as u32, Val::AnyRef(Some(argument)))?;
                }
                Ok(())
            })
            .unwrap();
        // Mutate after plan creation: plans must not retain an old schema copy.
        session
            .inspect(&descriptor, |mut store, value| {
                let descriptor = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                let schema = descriptor
                    .field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .as_array(&store)?
                    .unwrap();
                let first = schema.get(&mut store, 0)?;
                schema.set(&mut store, 1, first)
            })
            .unwrap();
        let object = constructor_runtime_call(
            &mut session,
            "source-construct-from-plan",
            &[&plan, &buffer],
        );
        session.collect().unwrap();
        let fields = session.data_fields(&object).unwrap();
        assert_eq!(fields.len(), 3);
        for (field, expected) in
            fields
                .iter()
                .zip([&arguments[1], &arguments[1], &arguments[2]])
        {
            assert!(
                session
                    .inspect(field, |mut store, value| {
                        let expected = expected.object().unwrap().to_rooted(&mut store);
                        wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                            &store,
                            value.unwrap_anyref().unwrap(),
                            &expected,
                        )
                    })
                    .unwrap()
            );
        }
        session
            .inspect(&buffer, |mut store, value| {
                let array = value.unwrap_anyref().unwrap().as_array(&store)?.unwrap();
                assert_eq!(array.len(&store)?, 3);
                for (index, argument) in arguments.iter().enumerate() {
                    let actual = array.get(&mut store, index as u32)?;
                    let expected = argument.object().unwrap().to_rooted(&mut store);
                    assert!(wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                        &store,
                        actual.unwrap_anyref().unwrap(),
                        &expected
                    )?);
                }
                Ok(())
            })
            .unwrap();
    }
}
#[test]
fn compiler_data_constructor_plan_keeps_padding_duplicates_and_live_schema() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval("(deftype ConstructorSchemaProbe [a c b])")
            .unwrap();
        let class = session.eval("ConstructorSchemaProbe").unwrap();
        let a = session
            .data_scalar(&portable::hir::Literal::Number(7.0))
            .unwrap();
        let b = session
            .data_scalar(&portable::hir::Literal::Number(11.0))
            .unwrap();
        let c = session
            .data_scalar(&portable::hir::Literal::Number(99.0))
            .unwrap();
        let descriptor = session.data_descriptor(&class, true).unwrap();
        session
            .inspect(&descriptor, |mut store, value| {
                let descriptor = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                let schema = descriptor
                    .field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .as_array(&store)?
                    .unwrap();
                let first = schema.get(&mut store, 0)?;
                schema.set(&mut store, 1, first)
            })
            .unwrap();
        for edited in [false, true] {
            if edited {
                session
                    .inspect(&descriptor, |mut store, value| {
                        let descriptor =
                            value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                        let schema = descriptor
                            .field(&mut store, 1)?
                            .unwrap_anyref()
                            .unwrap()
                            .as_array(&store)?
                            .unwrap();
                        let first = schema.get(&mut store, 0)?;
                        schema.set(&mut store, 2, first)
                    })
                    .unwrap();
            }
            for arguments in [
                vec![],
                vec![&a],
                vec![&a, &b],
                vec![&a, &b, &c],
                vec![&a, &b, &c, &a],
            ] {
                let old = legacy_construct(&mut session, &class, &arguments).unwrap();
                let new = session.data_construct(&class, &arguments).unwrap();
                session.collect().unwrap();
                let old_fields = session.data_fields(&old).unwrap();
                let new_fields = session.data_fields(&new).unwrap();
                assert_eq!(old_fields.len(), 3);
                assert_eq!(new_fields.len(), 3);
                for (left, right) in old_fields.iter().zip(&new_fields) {
                    assert!(
                        session
                            .inspect(left, |mut store, value| {
                                let right = right.object().unwrap().to_rooted(&mut store);
                                wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                                    &store,
                                    value.unwrap_anyref().unwrap(),
                                    &right,
                                )
                            })
                            .unwrap()
                    );
                }
            }
        }
        session
            .inspect(&descriptor, |mut store, value| {
                let descriptor = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                let schema = descriptor
                    .field(&mut store, 1)?
                    .unwrap_anyref()
                    .unwrap()
                    .as_array(&store)?
                    .unwrap();
                let invalid = Val::AnyRef(a.value.as_ref().map(|value| value.to_rooted(&mut store)));
                schema.set(&mut store, 2, invalid)
            })
            .unwrap();
        // Non-string names are not aliases in this internal ABI. Preserve
        // the existing indexed construction behavior instead of inventing
        // a new source-level schema rejection.
        for legacy in [true, false] {
            let value = if legacy {
                legacy_construct(&mut session, &class, &[&a, &b, &c]).unwrap()
            } else {
                session.data_construct(&class, &[&a, &b, &c]).unwrap()
            };
            let fields = session.data_fields(&value).unwrap();
            for (field, expected) in fields.iter().zip([&b, &b, &c]) {
                assert!(
                    session
                        .inspect(field, |mut store, value| {
                            let expected = expected.object().unwrap().to_rooted(&mut store);
                            wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                                &store,
                                value.unwrap_anyref().unwrap(),
                                &expected,
                            )
                        })
                        .unwrap()
                );
            }
        }
        let recovery = session.eval("42").unwrap();
        assert_eq!(
            crate::portable_repl::display(&mut session, &recovery).unwrap(),
            "42"
        );
    }
}
#[test]
fn compiler_data_constructor_plan_keeps_special_constructor_dispatch() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        let message = session
            .data_scalar(&portable::hir::Literal::String(
                "plan-message".encode_utf16().collect(),
            ))
            .unwrap();
        for factory in [
            "error-constructor",
            "range-error-constructor",
            "type-error-constructor",
        ] {
            let class = constructor_runtime_call(&mut session, factory, &[]);
            let descriptor = session.data_descriptor(&class, true).unwrap();
            for legacy in [true, false] {
                let value = if legacy {
                    legacy_construct(&mut session, &class, &[&message]).unwrap()
                } else {
                    session.data_construct(&class, &[&message]).unwrap()
                };
                session.collect().unwrap();
                session
                    .inspect(&value, |mut store, value| {
                        let error = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                        let found = error.field(&mut store, 0)?;
                        let expected = descriptor.object().unwrap().to_rooted(&mut store);
                        assert!(wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                            &store,
                            found.unwrap_anyref().unwrap(),
                            &expected
                        )?);
                        let message = error
                            .field(&mut store, 1)?
                            .unwrap_anyref()
                            .unwrap()
                            .as_array(&store)?
                            .unwrap();
                        let units: Vec<_> = message
                            .elems(&mut store)?
                            .map(|unit| unit.unwrap_i32() as u16)
                            .collect();
                        assert_eq!(units, "plan-message".encode_utf16().collect::<Vec<_>>());
                        Ok(())
                    })
                    .unwrap();
            }
            if factory != "range-error-constructor" {
                let replacement = session.eval("(fn [x] 73)").unwrap();
                session
                    .inspect(&descriptor, |mut store, value| {
                        let descriptor =
                            value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                        let cache = descriptor
                            .field(&mut store, 2)?
                            .unwrap_anyref()
                            .unwrap()
                            .as_array(&store)?
                            .unwrap();
                        let original = class.object().unwrap().to_rooted(&mut store);
                        let mut replaced = false;
                        for index in (1..cache.len(&store)?).step_by(2) {
                            let entry = cache.get(&mut store, index)?;
                            if let Some(entry) = entry.unwrap_anyref() {
                                if wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                                    &store, entry, &original,
                                )? {
                                    let replacement = replacement.object().unwrap().to_rooted(&mut store);
                                    cache.set(
                                        &mut store,
                                        index,
                                        Val::AnyRef(Some(replacement)),
                                    )?;
                                    replaced = true;
                                    break;
                                }
                            }
                        }
                        assert!(replaced, "live constructor cache entry");
                        Ok(())
                    })
                    .unwrap();
                for legacy in [true, false] {
                    let value = if legacy {
                        legacy_construct(&mut session, &class, &[&message]).unwrap()
                    } else {
                        session.data_construct(&class, &[&message]).unwrap()
                    };
                    session.collect().unwrap();
                    assert_eq!(
                        crate::portable_repl::display(&mut session, &value).unwrap(),
                        "73"
                    );
                }
                session
                    .inspect(&descriptor, |mut store, value| {
                        let descriptor =
                            value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                        let cache = descriptor
                            .field(&mut store, 2)?
                            .unwrap_anyref()
                            .unwrap()
                            .as_array(&store)?
                            .unwrap();
                        let replaced = replacement.object().unwrap().to_rooted(&mut store);
                        let mut restored = false;
                        for index in (1..cache.len(&store)?).step_by(2) {
                            let entry = cache.get(&mut store, index)?;
                            if let Some(entry) = entry.unwrap_anyref() {
                                if wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                                    &store, entry, &replaced,
                                )? {
                                    let original = class.object().unwrap().to_rooted(&mut store);
                                    cache.set(
                                        &mut store,
                                        index,
                                        Val::AnyRef(Some(original)),
                                    )?;
                                    restored = true;
                                    break;
                                }
                            }
                        }
                        assert!(
                            restored,
                            "restore constructor before dependent factory tests"
                        );
                        Ok(())
                    })
                    .unwrap();
            }
        }
        let object = constructor_runtime_call(&mut session, "object-constructor", &[]);
        let input = constructor_runtime_call(&mut session, "native-object-default-new", &[]);
        for legacy in [true, false] {
            let value = if legacy {
                legacy_construct(&mut session, &object, &[&input]).unwrap()
            } else {
                session.data_construct(&object, &[&input]).unwrap()
            };
            session.collect().unwrap();
            assert!(
                session
                    .inspect(&value, |mut store, value| {
                        let input = input.object().unwrap().to_rooted(&mut store);
                        wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                            &store,
                            value.unwrap_anyref().unwrap(),
                            &input,
                        )
                    })
                    .unwrap()
            );
        }
    }
}
#[test]
fn compiler_data_constructor_plan_preflight_ownership_fuel_and_interrupt_recovery() {
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval("(deftype ConstructorGuardProbe [a b])")
            .unwrap();
        let class = session.eval("ConstructorGuardProbe").unwrap();
        let a = session
            .data_scalar(&portable::hir::Literal::Number(7.0))
            .unwrap();
        let descriptor = session.data_descriptor(&class, true).unwrap();
        let bad_class = {
            let mut scope = RootScope::new(&mut session.store);
            let original = descriptor
                .object()
                .unwrap()
                .to_rooted(&mut scope)
                .as_struct(&scope)
                .unwrap()
                .unwrap();
            let ty = original.ty(&scope).unwrap();
            let allocator = wasmtime::StructRefPre::new(&mut scope, ty);
            let mut fields = original.fields(&mut scope).unwrap().collect::<Vec<_>>();
            fields[1] = Val::AnyRef(a.value.as_ref().map(|value| value.to_rooted(&mut scope)));
            let invalid = wasmtime::StructRef::new(&mut scope, &allocator, &fields)
                .unwrap()
                .to_anyref();
            let original = class
                .object()
                .unwrap()
                .to_rooted(&mut scope)
                .as_struct(&scope)
                .unwrap()
                .unwrap();
            let ty = original.ty(&scope).unwrap();
            let allocator = wasmtime::StructRefPre::new(&mut scope, ty);
            let mut fields = original.fields(&mut scope).unwrap().collect::<Vec<_>>();
            fields[crate::runtime_abi::UNIVERSAL_ENVIRONMENT as usize] = Val::AnyRef(Some(invalid));
            let invalid = wasmtime::StructRef::new(&mut scope, &allocator, &fields)
                .unwrap()
                .to_anyref();
            own(
                &mut scope,
                Val::AnyRef(Some(invalid)),
                session.identity,
                &session.handles,
            )
            .unwrap()
        };
        for legacy in [true, false] {
            let error = if legacy {
                legacy_construct(&mut session, &bad_class, &[&a, &a])
            } else {
                session.data_construct(&bad_class, &[&a, &a])
            }
            .unwrap_err();
            assert!(matches!(error, SessionError::Language(_)), "{error:?}");
        }
        let mut costs = Vec::new();
        for legacy in [true, false] {
            let request = session.operation_budget_scope().unwrap();
            let before = session.store.get_fuel().unwrap();
            let error = if legacy {
                legacy_construct(&mut session, &bad_class, &[&a, &a])
            } else {
                session.data_construct(&bad_class, &[&a, &a])
            }
            .unwrap_err();
            assert!(matches!(error, SessionError::Language(_)));
            costs.push(before - session.store.get_fuel().unwrap());
            drop(request);
        }
        assert_eq!(
            costs[0], costs[1],
            "invalid-schema preflight must precede argument allocation"
        );
        let mut foreign = Session::new().unwrap();
        let value = foreign
            .data_scalar(&portable::hir::Literal::Number(1.0))
            .unwrap();
        let before = session.stats();
        assert!(matches!(
            session.data_construct(&class, &[&value]),
            Err(SessionError::ForeignValue)
        ));
        assert_eq!(session.stats(), before);
        drop(session.data_construct(&class, &[&a, &a]).unwrap());
        session.set_operation_fuel(1000);
        for interrupt in [false, true] {
            let request = session.operation_budget_scope().unwrap();
            let before = session.stats();
            if interrupt {
                session.interrupt_handle().interrupt();
            } else {
                session.store.set_fuel(0).unwrap();
            }
            let error = session.data_construct(&class, &[&a, &a]).unwrap_err();
            if interrupt {
                assert!(error.is_interrupt(), "{error:?}");
            } else {
                assert!(
                    matches!(error, SessionError::Trap(ref error) if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel))
                );
            }
            assert_eq!(session.stats(), before);
            drop(request);
            let value = session
                .with_operation_budget(|session| session.data_construct(&class, &[&a, &a]))
                .unwrap();
            assert_eq!(session.data_fields(&value).unwrap().len(), 2);
        }
    }
}
#[test]
fn compiler_data_constructor_plan_preserves_fields_and_reduces_fuel() {
    let mut failures = Vec::new();
    for phase in [Phase::Runtime, Phase::Macro] {
        let mut session = Session::with_options_in(SessionOptions::default(), phase).unwrap();
        session
            .eval("(deftype ConstructorPlanProbe [a b])")
            .unwrap();
        let class = session.eval("ConstructorPlanProbe").unwrap();
        let a = session
            .data_scalar(&portable::hir::Literal::Number(7.0))
            .unwrap();
        let b = session
            .data_scalar(&portable::hir::Literal::Number(11.0))
            .unwrap();
        drop(legacy_construct(&mut session, &class, &[&a, &b]).unwrap());
        drop(session.data_construct(&class, &[&a, &b]).unwrap());
        let mut costs = Vec::new();
        for legacy in [true, false] {
            let request = session.operation_budget_scope().unwrap();
            let before = session.store.get_fuel().unwrap();
            let mut last = None;
            for _ in 0..1000 {
                last = Some(if legacy {
                    legacy_construct(&mut session, &class, &[&a, &b]).unwrap()
                } else {
                    session.data_construct(&class, &[&a, &b]).unwrap()
                });
            }
            costs.push(before - session.store.get_fuel().unwrap());
            drop(request);
            let value = last.unwrap();
            session.collect().unwrap();
            let fields = session.data_fields(&value).unwrap();
            assert_eq!(fields.len(), 2);
            for (field, expected) in fields.iter().zip([&a, &b]) {
                assert!(
                    session
                        .inspect(field, |mut store, value| {
                            let expected = expected.object().unwrap().to_rooted(&mut store);
                            wasmtime::Rooted::<wasmtime::AnyRef>::ref_eq(
                                &store,
                                value.unwrap_anyref().unwrap(),
                                &expected,
                            )
                        })
                        .unwrap()
                );
            }
        }
        eprintln!(
            "{phase:?} constructor plan legacy={} planned={}",
            costs[0], costs[1]
        );
        if costs[1] >= costs[0] {
            failures.push(format!("{phase:?}: {costs:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn operation_budget_host_exhaustion_and_next_request_recovery() {
    let mut session = Session::new().unwrap();
    session.set_operation_fuel(100);
    let error = session.with_operation_budget(|session| {
        for _ in 0..4 {
            session.charge_host_work(25)?;
        }
        assert_eq!(session.store.get_fuel().unwrap(), 0);
        session.charge_host_work(1)
    }).unwrap_err();
    assert!(matches!(error, SessionError::Trap(ref error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)));
    assert_eq!(session.operation_budget_depth.load(Ordering::SeqCst), 0);
    session.with_operation_budget(|session| {
        assert_eq!(session.store.get_fuel()?, 100);
        session.charge_host_work(17)?;
        assert_eq!(session.store.get_fuel()?, 83);
        Ok(())
    }).unwrap();
}

#[test]
fn operation_budget_request_hooks_and_nested_helpers_share_fuel() {
    let mut session = Session::new().unwrap();
    session.set_operation_fuel(100);
    session.begin_operation_budget().unwrap();
    session.charge_host_work(7).unwrap();
    session.with_operation_budget(|session| {
        assert_eq!(session.operation_budget_depth.load(Ordering::SeqCst), 2);
        session.budget()?;
        session.charge_host_work(11)
    }).unwrap();
    // Separate transformer calls inside the same prepare request cannot reset it.
    session.with_operation_budget(|session| session.charge_host_work(13)).unwrap();
    assert_eq!(session.store.get_fuel().unwrap(), 69);
    assert_eq!(session.operation_budget_depth.load(Ordering::SeqCst), 1);
    session.end_operation_budget();
    assert_eq!(session.store.get_fuel().unwrap(), 69);
    session.begin_operation_budget().unwrap();
    assert_eq!(session.store.get_fuel().unwrap(), 100);
    session.end_operation_budget();
}

#[test]
fn operation_budget_wasm_helpers_and_host_work_share_exhaustion() {
    let mut session = Session::new().unwrap();
    let function = session.eval("(fn [] 17)").unwrap();
    // Measure genuine helper consumption instead of assuming emitted instruction costs.
    let cost = session.with_operation_budget(|session| {
        let before = session.store.get_fuel()?;
        session.invoke(&function, &[])?;
        Ok(before - session.store.get_fuel()?)
    }).unwrap();
    assert!(cost > 0);
    session.set_operation_fuel(cost);
    let error = session.with_operation_budget(|session| {
        session.charge_host_work(cost)?;
        session.invoke(&function, &[])
    }).unwrap_err();
    assert!(matches!(error, SessionError::Trap(ref error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)));
    assert_eq!(session.store.get_fuel().unwrap(), 0,
        "dynamic restoration must preserve the exhausted operation's fuel");
    session.set_operation_fuel(10_000_000);
    session.with_operation_budget(|session| {
        let before = session.store.get_fuel()?;
        session.invoke(&function, &[])?;
        let after_first = session.store.get_fuel()?;
        session.invoke(&function, &[])?;
        assert!(after_first < before);
        assert!(session.store.get_fuel()? < after_first,
            "a repeated invoke must not replenish helper fuel");
        Ok(())
    }).unwrap();
}

#[test]
fn operation_budget_nested_entry_preserves_interrupt_for_host_decoder() {
    let mut session = Session::new().unwrap();
    session.set_operation_fuel(100);
    let interrupt = session.host_work_interrupt();
    let error = session.with_operation_budget(|session| {
        session.charge_host_work(7)?;
        interrupt.store(true, Ordering::SeqCst);
        session.with_operation_budget(|session| {
            session.budget()?;
            assert!(interrupt.load(Ordering::SeqCst));
            Session::consume_host_work(session.store.as_context_mut(), 1, &interrupt)
                .map_err(Into::into)
        })
    }).unwrap_err();
    assert!(error.is_interrupt());
    assert_eq!(session.store.get_fuel().unwrap(), 0);
    assert!(!interrupt.load(Ordering::SeqCst));
    assert_eq!(session.operation_budget_depth.load(Ordering::SeqCst), 0);
    session.with_operation_budget(|session| session.charge_host_work(1)).unwrap();
    assert_eq!(session.store.get_fuel().unwrap(), 99);
}

#[test]
fn operation_budget_panic_unwinds_all_nested_scope_depths() {
    let mut session = Session::new().unwrap();
    session.set_operation_fuel(100);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), SessionError> = session.with_operation_budget(|session| {
            session.charge_host_work(17)?;
            session.with_operation_budget(|session| {
                session.charge_host_work(19)?;
                panic!("intentional operation-budget unwind")
            })
        });
    }));
    assert!(panic.is_err());
    assert_eq!(session.operation_budget_depth.load(Ordering::SeqCst), 0);
    assert_eq!(session.store.get_fuel().unwrap(), 64);
    session.with_operation_budget(|session| {
        assert_eq!(session.store.get_fuel()?, 100);
        session.charge_host_work(1)
    }).unwrap();
}

std::thread_local! {
    static INTERRUPT_ASYNC_RECOVERY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OBSERVED_RECOVERY_INTERRUPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(super) fn before_async_recovery(handle: &InterruptHandle) {
    if INTERRUPT_ASYNC_RECOVERY.with(|armed| armed.replace(false)) {
        // This raises the real engine epoch and exercises the Store callback.
        // It runs immediately before the real runtime recovery call.
        handle.interrupt();
    }
}
pub(super) fn observe_async_recovery(result: &wasmtime::Result<()>) {
    if matches!(result, Err(error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::Interrupt))
    {
        OBSERVED_RECOVERY_INTERRUPT.with(|observed| observed.set(true));
    }
}

#[test]
fn session_lifecycle_secondary_interrupt_preserves_async_fuel_trap_and_retires_roots() {
    fn value<C: AsContextMut<Data = ()>>(
        scope: &mut RootScope<C>,
        runtime: Instance,
        name: &str,
        args: &[Val],
    ) -> Val {
        let mut result = [Val::null_any_ref()];
        runtime
            .get_func(&mut *scope, name)
            .unwrap()
            .call(&mut *scope, args, &mut result)
            .unwrap();
        result[0].clone()
    }
    let mut session = Session::new_repl().unwrap();
    session
        .eval("(def effects 0) (def join-effects 0) (def ^:dynamic *value* 1)")
        .unwrap();
    let resume = session.eval(
        "(fn [c] (do (set! effects (+ effects 1)) (binding [*value* 7] (str (reify Object (toString [_] (set! join-effects (+ join-effects 1)) (loop [] (recur))))))))",
    ).unwrap();
    let runtime = session.runtime;
    let scheduler = session.scheduler;
    let (producer, token, caller) = {
        let mut scope = RootScope::new(&mut session.store);
        let caller = dynamic_checkpoint(&mut scope, runtime).unwrap();
        let producer = value(&mut scope, scheduler, "future-pending-new", &[]);
        let slots = value(&mut scope, runtime, "args-new", &[Val::I32(0)]);
        let unwind = value(&mut scope, runtime, "args-new", &[Val::I32(0)]);
        let frame = value(&mut scope, runtime, "dynamic-fork", &[]);
        let nil = value(&mut scope, runtime, "nil", &[]);
        // Continuation pc/generation/event fields are raw i31 scalars.
        let zero = Val::AnyRef(Some(wasmtime::AnyRef::from_i31(
            &mut scope,
            wasmtime::I31::wrapping_u32(0),
        )));
        let state = value(&mut scope, runtime, "args-new", &[Val::I32(8)]);
        let array = state
            .unwrap_anyref()
            .unwrap()
            .as_array(&scope)
            .unwrap()
            .unwrap();
        for (index, item) in [
            zero.clone(),
            slots,
            unwind,
            frame,
            producer.clone(),
            zero.clone(),
            zero,
            nil,
        ]
        .into_iter()
        .enumerate()
        {
            array.set(&mut scope, index as u32, item).unwrap();
        }
        let continuation = value(&mut scope, scheduler, "async-continuation-new", &[state]);
        let resume = Val::AnyRef(resume.value.as_ref().map(|value| value.to_rooted(&mut scope)));
        let token = value(
            &mut scope,
            scheduler,
            "async-task-start",
            &[continuation, resume],
        );
        (
            own(&mut scope, producer, session.identity, &session.handles).unwrap(),
            own(&mut scope, token, session.identity, &session.handles).unwrap(),
            caller,
        )
    };
    session.set_operation_fuel(1_000_000);
    OBSERVED_RECOVERY_INTERRUPT.with(|observed| observed.set(false));
    INTERRUPT_ASYNC_RECOVERY.with(|armed| armed.set(true));
    let error = session.run_async_turn().unwrap_err();
    assert!(
        matches!(&error, SessionError::Trap(error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)),
        "{error:?}"
    );
    assert!(
        !error.is_interrupt(),
        "secondary interrupt must not replace OutOfFuel"
    );
    assert!(
        OBSERVED_RECOVERY_INTERRUPT.with(|observed| observed.replace(false)),
        "the real recovery call must actually receive Interrupt"
    );
    assert!(!INTERRUPT_ASYNC_RECOVERY.with(|armed| armed.get()));
    assert!(!session.interrupt.load(Ordering::SeqCst));
    assert!(!session.store.has_pending_exception());
    {
        let mut scope = RootScope::new(&mut session.store);
        let current = dynamic_checkpoint(&mut scope, runtime).unwrap();
        // Either root may be nil; two nils are the same root.
        for (current, caller) in [
            (&current.frame, &caller.frame),
        ] {
            let current = current.as_ref().map(|root| root.to_rooted(&mut scope));
            let caller = caller.as_ref().map(|root| root.to_rooted(&mut scope));
            match (current, caller) {
                (Some(current), Some(caller)) => {
                    assert!(wasmtime::Rooted::ref_eq(&scope, &current, &caller).unwrap())
                }
                (current, caller) => assert!(current.is_none() && caller.is_none()),
            }
        }
    }
    session.set_operation_fuel(1_000_000);
    assert!(
        !session.run_async_turn().unwrap(),
        "next turn must finish retirement without replay"
    );
    assert!(
        !session.run_async_turn().unwrap(),
        "retirement is idempotent"
    );
    assert!(!session.store.has_pending_exception());
    let mut counts = [Val::I32(-1), Val::I32(-1)];
    scheduler
        .get_func(&mut session.store, "async-scheduler-counts")
        .unwrap()
        .call(&mut session.store, &[], &mut counts)
        .unwrap();
    assert_eq!((counts[0].unwrap_i32(), counts[1].unwrap_i32()), (0, 0));
    // Even with the old token retained by a host root, it cannot reenqueue.
    session
        .inspect(&token, |mut store, token| {
            let mut result = [Val::I32(-1)];
            scheduler
                .get_func(&mut store, "async-registration-enqueue")
                .unwrap()
                .call(&mut store, &[token, Val::I32(0)], &mut result)?;
            assert_eq!(result[0].unwrap_i32(), 0);
            Ok(())
        })
        .unwrap();
    session
        .inspect(&producer, |mut store, producer| {
            let mut status = [Val::I32(-1)];
            scheduler
                .get_func(&mut store, "future-status")
                .unwrap()
                .call(&mut store, &[producer], &mut status)?;
            assert_eq!(status[0].unwrap_i32(), 2, "trapped producer is failed");
            Ok(())
        })
        .unwrap();
    for (source, expected) in [
        ("effects", "1"),
        ("join-effects", "1"),
        ("*value*", "1"),
        ("(+ 20 22)", "42"),
    ] {
        let result = session.eval(source).unwrap();
        assert_eq!(
            crate::portable_repl::display(&mut session, &result).unwrap(),
            expected
        );
    }
}

#[test]
fn session_lifecycle_reset_unknown_producer_preserves_store_and_retries_cleanup() {
    let mut session = Session::new_repl().unwrap();
    let mut macros = crate::portable_macros::CompiledMacros::new().unwrap();
    session.eval_with_macros(
        "(ns reset-callback-test (:require [suss.async]) (:require-macros [suss.async :refer [future]]))",
        &mut macros,
    ).unwrap();
    session.eval("(def effects 0)").unwrap();
    let make = session.eval_with_macros(
        "(fn [dependency cleanup] (suss.async/future (try (suss.async/await* dependency) (finally (suss.async/await* cleanup) (set! effects (+ effects 1))))))",
        &mut macros,
    ).unwrap();
    let dependency = session.pending_future().unwrap();
    // Source completion has no native cancellation hook/known host producer.
    let cleanup = session.eval("(suss.async/completion)").unwrap();
    let task = session.invoke(&make, &[&dependency, &cleanup]).unwrap();
    assert!(session.run_async_turn().unwrap());
    assert!(
        !session.run_async_turn().unwrap(),
        "task is awaiting host completion"
    );
    assert!(session.cancel_future(&task).unwrap());
    assert!(session.run_async_turn().unwrap());
    assert!(
        !session.run_async_turn().unwrap(),
        "cancellation cleanup is suspended too"
    );
    session.collect().unwrap();

    let identity = session.identity;
    assert!(matches!(session.reset(), Err(SessionError::ResetPending)));
    assert_eq!(session.identity, identity);
    assert!(
        matches!(
            crate::portable_repl::reset_compiled(&mut session, &mut macros),
            Err(SessionError::ResetPending)
        ),
        "compiled REPL cannot bypass retirement"
    );
    assert_eq!(session.identity, identity);
    let effects = session.eval("effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "0"
    );
    let old_payload = session.eval("42").unwrap();
    assert!(
        session.resolve_future(&cleanup, &old_payload).unwrap(),
        "old Store remains available for explicit cleanup completion"
    );
    assert!(session.run_async_turn().unwrap());
    assert!(!session.run_async_turn().unwrap());
    let effects = session.eval("effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "1"
    );
    crate::portable_repl::reset_compiled(&mut session, &mut macros).unwrap();
    assert!(
        !session.run_async_turn().unwrap(),
        "old scheduler work cannot cross reset"
    );
    session.eval("(def effects 0)").unwrap();
    let payload = session.eval("42").unwrap();
    let before = session.stats();
    // A fresh payload avoids rejection merely because the payload is stale:
    // the old pending target itself must fail before runtime settlement.
    for old in [&dependency, &cleanup, &task] {
        assert!(matches!(
            session.resolve_future(old, &payload),
            Err(SessionError::ForeignValue)
        ));
        assert!(matches!(
            session.reject_future(old, &payload),
            Err(SessionError::ForeignValue)
        ));
        assert!(matches!(
            session.cancel_future(old),
            Err(SessionError::ForeignValue)
        ));
        assert_eq!(session.stats(), before);
        assert!(!session.store.has_pending_exception());
    }
    assert!(
        !session.run_async_turn().unwrap(),
        "late callbacks cannot queue an old continuation"
    );
    let effects = session.eval("effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "0"
    );

    session.eval_with_macros(
        "(ns reset-callback-test (:require [suss.async]) (:require-macros [suss.async :refer [future]]))",
        &mut macros,
    ).unwrap();
    let make = session.eval_with_macros(
        "(fn [dependency] (suss.async/future (suss.async/await* dependency) (set! user/effects (+ user/effects 1))))",
        &mut macros,
    ).unwrap();
    let pending = session.pending_future().unwrap();
    let fresh_task = session.invoke(&make, &[&pending]).unwrap();
    assert!(session.run_async_turn().unwrap());
    assert!(!session.run_async_turn().unwrap());
    assert!(session.resolve_future(&pending, &payload).unwrap());
    assert!(!session.reject_future(&pending, &payload).unwrap());
    assert!(session.run_async_turn().unwrap());
    assert!(!session.run_async_turn().unwrap());
    session.collect().unwrap();
    let effects = session.eval("user/effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "1"
    );
    drop(fresh_task);
    // This covers native generation checks, not disposal of real host I/O
    // resources or transport of canonical component callbacks.
}

#[test]
fn session_lifecycle_reset_host_hook_once_and_cleanup_catches_cancellation() {
    struct ReadGuard(Arc<AtomicUsize>);
    impl Drop for ReadGuard {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let mut session = Session::new_repl().unwrap();
    let mut macros = crate::portable_macros::CompiledMacros::new().unwrap();
    session.eval_with_macros(
        "(ns hooked-reset (:require [suss.async]) (:require-macros [suss.async :refer [future]]))",
        &mut macros,
    ).unwrap();
    session.eval("(def effects 0)").unwrap();
    let make = session.eval_with_macros(
        "(fn [dependency cleanup gate] (suss.async/future (try (suss.async/await* dependency) (finally (try (suss.async/await* cleanup) (catch :default cancelled (set! effects (+ effects 10)))) (suss.async/await* gate) (set! effects (+ effects 1))))))",
        &mut macros,
    ).unwrap();
    let dependency = session.pending_future().unwrap();
    let guard = ReadGuard(drops.clone());
    let called = calls.clone();
    let cleanup = session
        .pending_future_with_cancel(move || {
            called.fetch_add(1, Ordering::SeqCst);
            drop(guard);
        })
        .unwrap();
    let gate = session.eval("(suss.async/completion)").unwrap();
    let task = session
        .invoke(&make, &[&dependency, &cleanup, &gate])
        .unwrap();
    assert!(session.run_async_turn().unwrap());
    assert!(!session.run_async_turn().unwrap());
    let identity = session.identity;
    assert!(matches!(session.reset(), Err(SessionError::ResetPending)));
    assert_eq!(session.identity, identity);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        drops.load(Ordering::SeqCst),
        1,
        "captured host read guard is released"
    );
    assert_eq!(session.stats().pending_host_requests, 0);
    let effects = session.eval("effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "10",
        "cleanup must catch a cancellation event, not a fabricated Ready"
    );
    assert!(matches!(session.reset(), Err(SessionError::ResetPending)));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "reset retries never replay host hooks"
    );
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    let payload = session.eval("42").unwrap();
    assert!(
        !session.resolve_future(&cleanup, &payload).unwrap(),
        "cancelled cleanup stays terminal"
    );
    assert!(session.resolve_future(&gate, &payload).unwrap());
    assert!(session.run_async_turn().unwrap());
    assert!(!session.run_async_turn().unwrap());
    let effects = session.eval("effects").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &effects).unwrap(),
        "11",
        "the old Store executes the remaining cleanup exactly once"
    );
    session.reset().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert!(matches!(
        session.cancel_future(&task),
        Err(SessionError::ForeignValue)
    ));
    assert!(!session.run_async_turn().unwrap());
}

#[test]
fn session_lifecycle_host_registry_roots_are_independent_and_completion_releases_hook() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut session = Session::new().unwrap();
    let called = calls.clone();
    let settled = session
        .pending_future_with_cancel(move || {
            called.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    assert_eq!(session.stats().pending_host_requests, 1);
    assert_eq!(session.stats().external_value_handles, 1);
    let payload = session.eval("42").unwrap();
    assert!(session.resolve_future(&settled, &payload).unwrap());
    assert_eq!(session.stats().pending_host_requests, 0);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "normal completion must not cancel host I/O"
    );
    drop(settled);
    drop(payload);
    let called = calls.clone();
    let pending = session
        .pending_future_with_cancel(move || {
            called.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    drop(pending);
    assert_eq!(session.stats().external_value_handles, 0);
    assert_eq!(
        session.stats().pending_host_requests,
        1,
        "host registry independently owns its root"
    );
    session.collect().unwrap();
    assert_eq!(session.stats().pending_host_requests, 1);
    session.reset().unwrap();
    assert_eq!(session.stats().pending_host_requests, 0);
    assert_eq!(session.stats().external_value_handles, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    session.reset().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn collector_settings_default_to_copying_and_validate_overrides() {
    use std::env::VarError::NotPresent;
    let setting = |value: &str| Ok(value.to_owned());
    assert!(matches!(
        collector_settings(Err(NotPresent), Err(NotPresent)),
        Ok((wasmtime::Collector::Copying, GC_HEAP_INITIAL_SIZE))
    ));
    assert!(matches!(
        collector_settings(setting("null"), setting("0")),
        Ok((wasmtime::Collector::Null, 0))
    ));
    assert!(matches!(
        collector_settings(setting("copying"), setting("256")),
        Ok((wasmtime::Collector::Copying, 268_435_456))
    ));
    for (gc, initial) in [("drc", "1"), ("auto", "1"), ("copying", "-1"), ("copying", "1.5")] {
        assert!(collector_settings(setting(gc), setting(initial)).is_err(), "{gc} {initial}");
    }
}
#[test]
fn session_lifecycle_native_callback_trap_restores_dynamic_context() {
    let mut session = Session::new().unwrap();
    session.eval("(def ^:dynamic *value* 1.0)").unwrap();
    let body = session
        .eval("(fn [] (binding [*value* 7] (loop [] (recur))))")
        .unwrap();
    let invoke = session
        .runtime
        .get_func(&mut session.store, "invoke")
        .unwrap();
    let args_new = session
        .runtime
        .get_func(&mut session.store, "args-new")
        .unwrap();
    session.store.set_fuel(5_000).unwrap();
    let result = session.inspect(&body, |mut store, body| {
        let mut args = [Val::null_any_ref()];
        args_new.call(&mut store, &[Val::I32(0)], &mut args)?;
        invoke.call(
            &mut store,
            &[body, args[0].clone()],
            &mut [Val::null_any_ref()],
        )
    });
    assert!(matches!(result, Err(SessionError::Trap(_))));
    session.set_operation_fuel(50_000);
    let value = session.eval("*value*").unwrap();
    let bits = session
        .inspect(&value, |mut store, value| {
            let number = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            Ok(number.field(&mut store, 0)?.unwrap_f64())
        })
        .unwrap();
    assert_eq!(bits.to_bits(), 1.0f64.to_bits());
}
#[test]
fn session_lifecycle_numeric_helper_trap_resets_interrupted_rust_stack() {
    let mut session = Session::new().unwrap();
    let value = session.eval("\"1.2345678901234567890123456789\"").unwrap();
    let function = session
        .runtime
        .get_func(&mut session.store, "coerce-number")
        .unwrap();
    let stack = session
        .runtime
        .get_global(&mut session.store, "numeric-stack-pointer")
        .unwrap();
    let initial = stack.get(&mut session.store).unwrap_i32();
    let mut interrupted = false;
    for fuel in (64..=4096).step_by(64) {
        stack.set(&mut session.store, Val::I32(initial)).unwrap();
        session.store.set_fuel(fuel).unwrap();
        let result = session.inspect(&value, |mut scope, value| {
            let mut output = [Val::F64(0)];
            function.call(&mut scope, &[value], &mut output)?;
            Ok(output[0].unwrap_f64())
        });
        if matches!(result, Err(SessionError::Trap(ref error)) if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel))
            && stack.get(&mut session.store).unwrap_i32() != initial
        {
            interrupted = true;
            break;
        }
    }
    assert!(
        interrupted,
        "must actually interrupt a Rust helper frame, not just its GC copy loop"
    );
    session.set_operation_fuel(100000);
    // A double, so the string conversion calls the numeric helper.
    let output = session.eval("(suss.bootstrap/value-add 42.5 \"\")").unwrap();
    let units = session
        .inspect(&output, |mut scope, value| {
            let array = value.unwrap_anyref().unwrap().as_array(&scope)?.unwrap();
            Ok(array
                .elems(&mut scope)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>())
        })
        .unwrap();
    assert_eq!(units, [52, 50, 46, 53]);
    assert_eq!(stack.get(&mut session.store).unwrap_i32(), initial);
}
#[test]
fn session_lifecycle_native_callback_foreign_exception_does_not_poison_the_store() {
    let mut session = Session::new().unwrap();
    let value = session.eval("7").unwrap();
    let error = session
        .inspect(&value, |mut store, _| -> wasmtime::Result<()> {
            let ty = wasmtime::ExnType::new(store.engine(), [ValType::I32])?;
            let tag = Tag::new(&mut store, &ty.tag_type())?;
            let allocator = wasmtime::ExnRefPre::new(&mut store, ty);
            let exception =
                wasmtime::ExnRef::new(&mut store, &allocator, &tag, &[Val::I32(42)])?;
            store.throw(exception)
        })
        .unwrap_err();
    assert!(matches!(error, SessionError::Host(_)));
    assert!(!session.store.has_pending_exception());
    session.eval("42").unwrap();
}
#[test]
fn session_lifecycle_callback_translated_exception_clears_pending_state() {
    let mut session = Session::new().unwrap();
    let value = session.eval("7").unwrap();
    for translated_success in [false, true] {
        let error = session
            .inspect(&value, |mut store, _| -> wasmtime::Result<()> {
                let ty = wasmtime::ExnType::new(store.engine(), [ValType::I32])?;
                let tag = Tag::new(&mut store, &ty.tag_type())?;
                let allocator = wasmtime::ExnRefPre::new(&mut store, ty);
                let exception =
                    wasmtime::ExnRef::new(&mut store, &allocator, &tag, &[Val::I32(42)])?;
                let thrown = store.throw::<()>(exception);
                if translated_success {
                    let _ = thrown;
                    Ok(())
                } else {
                    thrown.map_err(|_| {
                        wasmtime::Error::msg("native callback translated exception")
                    })
                }
            })
            .unwrap_err();
        let SessionError::Host(error) = error else {
            panic!("translated callback exceptions must be host errors")
        };
        assert!(error.to_string().contains(if translated_success {
            "returned success with a pending exception"
        } else {
            "native callback translated exception"
        }));
        assert!(!session.store.has_pending_exception());
        assert_eq!(session.stats().external_value_handles, 1);
        let next = session.eval("42.0").unwrap();
        let bits = session
            .inspect(&next, |mut store, value| {
                let number = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
                let fields = number.fields(&mut store)?.collect::<Vec<_>>();
                let [Val::F64(bits)] = fields.as_slice() else {
                    panic!("expected exact Number layout")
                };
                Ok(*bits)
            })
            .unwrap();
        assert_eq!(bits, 42.0f64.to_bits());
    }
}
#[test]
fn session_lifecycle_all_artifacts_are_gated_before_allocating_or_publishing_cells() {
    let mut session = Session::new().unwrap();
    let prepared =
        portable::prepare_fragment("(def ghost 7)", &registry_lock(&session.compiler).environment, Phase::Runtime)
            .unwrap();
    let before = session.stats();
    assert!(matches!(
        session.install(
            &[&prepared.wasm, &[]],
            prepared.environment.clone(),
            &prepared.cells
        ),
        Err(SessionError::Host(_))
    ));
    assert_eq!(session.stats(), before);
    assert!(matches!(
        session.eval("ghost"),
        Err(SessionError::Compile(_))
    ));
    // A missing actual cell import also fails linking before publication/eval.
    assert!(matches!(
        session.install(&[&prepared.wasm], prepared.environment, &[]),
        Err(SessionError::Host(_))
    ));
    assert_eq!(session.stats(), before);
    assert!(matches!(
        session.eval("ghost"),
        Err(SessionError::Compile(_))
    ));
}
#[test]
fn session_lifecycle_compiler_build_identity_is_checked_before_any_cells() {
    fn read_uleb(bytes: &[u8], offset: &mut usize) -> usize {
        let mut value = 0usize;
        let mut shift = 0;
        loop {
            let byte = bytes[*offset];
            *offset += 1;
            value |= ((byte & 127) as usize) << shift;
            if byte & 128 == 0 {
                return value;
            }
            shift += 7;
        }
    }
    fn write_uleb(mut value: usize, bytes: &mut Vec<u8>) {
        loop {
            let mut byte = (value & 127) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 128;
            }
            bytes.push(byte);
            if value == 0 {
                break;
            }
        }
    }
    let mut session = Session::new().unwrap();
    session.eval("(def keep 17.0)").unwrap();
    let prepared =
        portable::prepare_fragment("(def ghost 7)", &registry_lock(&session.compiler).environment, Phase::Runtime)
            .unwrap();
    // Remove the source identity section if emitted, keeping every other
    // byte intact. This fixture runs before and after the production gate.
    let mut wasm = prepared.wasm[..8].to_vec();
    let mut offset = 8;
    while offset < prepared.wasm.len() {
        let start = offset;
        let id = prepared.wasm[offset];
        offset += 1;
        let length = read_uleb(&prepared.wasm, &mut offset);
        let end = offset + length;
        let skip = if id == 0 {
            let mut name_offset = offset;
            let name_length = read_uleb(&prepared.wasm, &mut name_offset);
            &prepared.wasm[name_offset..name_offset + name_length] == b"suss.source-artifact"
        } else {
            false
        };
        if !skip {
            wasm.extend_from_slice(&prepared.wasm[start..end]);
        }
        offset = end;
    }
    let abi = runtime_abi::Manifest::default();
    let manifest = portable::artifact_identity::Manifest {
        format_version: 2,
        compiler_source_sha256: "0".repeat(64),
        runtime_abi: abi.runtime_abi,
        compiler: abi.compiler,
        wasm_tools: abi.wasm_tools,
        target: "portable-wasm-gc-shared-abi".into(),
        profile: "default".into(),
        flags: vec![],
        phase: Some("runtime".into()),
        source_sha256: Some(portable::bootstrap::sha256(b"(def ghost 7)")),
        source_path: None,
        macro_dependencies: None,
        wasm_sha256: portable::bootstrap::sha256(&wasm),
    };
    let mut data = Vec::new();
    write_uleb(b"suss.source-artifact".len(), &mut data);
    data.extend_from_slice(b"suss.source-artifact");
    data.extend_from_slice(suss_reader::edn::to_string(&manifest).unwrap().as_bytes());
    wasm.push(0);
    write_uleb(data.len(), &mut wasm);
    wasm.extend_from_slice(&data);
    let before = session.stats();
    let result = session.install(
        &[&prepared.wasm, &wasm],
        prepared.environment,
        &prepared.cells,
    );
    let error = result
        .expect_err("same package version with incompatible compiler bytes must be rejected");
    assert!(
        error.to_string().contains("compiler build identity"),
        "{error}"
    );
    assert_eq!(session.stats(), before);
    assert!(matches!(
        session.eval("ghost"),
        Err(SessionError::Compile(_))
    ));
    let keep = session.eval("keep").unwrap();
    let bits = session
        .inspect(&keep, |mut store, value| {
            let number = value.unwrap_anyref().unwrap().as_struct(&store)?.unwrap();
            let fields = number.fields(&mut store)?.collect::<Vec<_>>();
            let [Val::F64(bits)] = fields.as_slice() else {
                panic!("Expected ordinary number")
            };
            Ok(*bits)
        })
        .unwrap();
    assert_eq!(bits, 17.0f64.to_bits());
}

#[test]
fn session_lifecycle_phase_identity_rejects_entire_batch_before_publication() {
    let mut session = Session::new().unwrap();
    session.eval("(def keep 17)").unwrap();
    let prepared =
        portable::prepare_fragment("(def ghost 7)", &registry_lock(&session.compiler).environment, Phase::Runtime)
            .unwrap();
    let wrong_phase = portable::artifact_identity::annotate_source(
        &prepared.wasm,
        Phase::Macro,
        Some(&portable::SourceOrigin::new("(def ghost 7)", None)),
        Some(&[]),
    )
    .unwrap();
    // These are valid executable bytes with a valid body digest, but belong
    // to the other isolated phase. Even the preceding valid fragment must
    // not allocate or publish its staged bindings on this failure.
    portable::artifact_identity::verify(&wrong_phase, Default::default()).unwrap();
    let before = session.stats();
    let result = session.install(
        &[&prepared.wasm, &wrong_phase],
        prepared.environment,
        &prepared.cells,
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("phase identity mismatch")
    );
    assert_eq!(session.stats(), before);
    assert!(matches!(
        session.eval("ghost"),
        Err(SessionError::Compile(_))
    ));
    let keep = session.eval("keep").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &keep).unwrap(),
        "17"
    );
    // A failed batch must leave the ordinary loader usable.
    let recovered = session.eval("(def ghost 23)").unwrap();
    assert_eq!(
        crate::portable_repl::display(&mut session, &recovered).unwrap(),
        "23"
    );
}
