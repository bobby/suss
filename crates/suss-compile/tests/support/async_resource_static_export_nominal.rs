//! Distinct imported resource types with independent native wrapper witnesses.
//! Derives the existing static-export provider and contextual ownership controls.
use super::*;
struct OtherCounter(HostCounter);
const OTHER_SOURCE: &str = r#"
(defn make [value ticket]
 (future
  (check-init)
  (let [l (await (host/make value ticket))
        r (await (other/make 9223372036854775825N (+ ticket 10)))]
   (when-not (and (rejected (fn [] (host/relay r 901)))
                  (rejected (fn [] (other/relay l 902)))) (throw "wrong nominal provider accepted before move"))
   (let [lf (host/relay l (+ ticket 20)) rf (other/relay r (+ ticket 30))]
    (stale l) (stale r)
    (let [ll (await lf) rr (await rf)]
     (when-not (and (rejected (fn [] (host/relay rr 903)))
                    (rejected (fn [] (other/relay ll 904)))) (throw "wrong nominal provider accepted after return"))
     (stale l) (stale r)
     (suss.resource/close! rr)
     ll)))))"#;
fn compile_nominal(canonical: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("app.sus");
    let wit = dir.path().join("api.wit");
    let mut schema = super::super::WIT
        .replace(
            "world api {",
            r#"interface alternate {
 resource different {
  make:static async func(value:u64,ticket:u32)->own<different>;
  relay:static async func(value:own<different>,ticket:u32)->own<different>;
 }
}
world api { import other:alternate;"#,
        )
        .replace(
            " export run:async func(value:u64,close:bool)->u64;",
            " export service:factory; export mirror:factory;",
        );
    if canonical {
        schema = schema.replace(" import maker:factory;", " import factory;");
    }
    std::fs::write(&wit, schema).unwrap();
    std::fs::write(
        &source,
        format!(
            "{}\n{OTHER_SOURCE}",
            SOURCE.replace("[host] [suss.async]", "[host] [other] [suss.async]")
        ),
    )
    .unwrap();
    let options = AotOptions {
        exports: ["service", "mirror"]
            .into_iter()
            .flat_map(|interface| {
                ["make", "relay", "consume"].into_iter().map(move |name| {
                    (
                        format!("{interface}#[static]marker.{name}"),
                        Symbol::namespaced("app", name),
                    )
                })
            })
            .collect(),
        async_imports: ["make", "relay", "consume"]
            .into_iter()
            .map(|name| AsyncImportMapping {
                wit_name: format!(
                    "{}#[static]marker.{name}",
                    super::super::provider(canonical)
                ),
                source: Symbol::namespaced("host", name),
            })
            .chain(
                ["make", "relay"]
                    .into_iter()
                    .map(|name| AsyncImportMapping {
                        wit_name: format!("other#[static]different.{name}"),
                        source: Symbol::namespaced("other", name),
                    }),
            )
            .collect(),
        ..Default::default()
    };
    let mut resolve = wit_parser::Resolve::default();
    let (package, _) = resolve.push_path(&wit).unwrap();
    let world = resolve.select_world(&[package], Some("api")).unwrap();
    for (importing, items) in [
        (true, &resolve.worlds[world].imports),
        (false, &resolve.worlds[world].exports),
    ] {
        let mut actual = vec![];
        for (key, item) in items {
            if let wit_parser::WorldItem::Interface { id, .. } = item {
                for (name, function) in &resolve.interfaces[*id].functions {
                    assert!(matches!(
                        function.kind,
                        wit_parser::FunctionKind::AsyncStatic(_)
                    ));
                    actual.push(format!("{}#{name}", resolve.name_world_key(key)));
                }
            }
        }
        let mut mapped = if importing {
            options
                .async_imports
                .iter()
                .map(|m| m.wit_name.clone())
                .collect::<Vec<_>>()
        } else {
            options.exports.iter().map(|m| m.0.clone()).collect()
        };
        actual.sort();
        mapped.sort();
        assert_eq!(actual, mapped);
    }
    println!(
        "public-file-aot static-export-nominal canonical={canonical} imported-static-functions=5 exported-static-functions=6 distinct-native-wrappers=2 compiler-source-sha256={}",
        suss_compile::compiler_source_sha256()
    );
    compile_file_with_options(&source, &wit, Some("api"), &[], &options).unwrap()
}
fn other_return(
    accessor: &wasmtime::component::Accessor<State>,
    owner: HostCounter,
) -> wasmtime::Result<Resource<OtherCounter>> {
    accessor.with(|mut access| {
        let mut ctx = access.as_context_mut();
        let resource = ctx.data_mut().table.push(OtherCounter(owner))?;
        ctx.data_mut().peak_rep = ctx.data().peak_rep.max(resource.rep());
        ctx.gc(None)?;
        Ok(resource)
    })
}
fn nominal_linker(canonical: bool) -> Linker<State> {
    let mut linker = super::super::linker(canonical);
    let mut other = linker.instance("other").unwrap();
    other
        .resource(
            "different",
            ResourceType::host::<OtherCounter>(),
            |mut ctx, rep| {
                let owner = ctx
                    .data_mut()
                    .table
                    .delete(Resource::<OtherCounter>::new_own(rep))?
                    .0;
                ctx.data()
                    .trace
                    .lock()
                    .unwrap()
                    .canonical_drops
                    .push(owner.id);
                drop(owner);
                ctx.gc(None)?;
                Ok(())
            },
        )
        .unwrap();
    other
        .func_wrap_concurrent(
            "[static]different.make",
            |accessor, (value, ticket): (u64, u32)| {
                let resource =
                    accessor.with(|mut access| fresh(&mut access.as_context_mut(), value));
                Box::pin(async move {
                    let mut operation = take(accessor, resource?, ticket);
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let resource = other_return(accessor, owner)?;
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((resource,))
                })
            },
        )
        .unwrap();
    other
        .func_wrap_concurrent(
            "[static]different.relay",
            |accessor, (owner, ticket): (Resource<OtherCounter>, u32)| {
                let resource = accessor.with(|mut access| {
                    if ticket >= 900 {
                        return Err(wasmtime::Error::msg(
                            "invalid nominal call entered native provider",
                        ));
                    }
                    let mut ctx = access.as_context_mut();
                    let owner = ctx.data_mut().table.delete(owner)?.0;
                    Ok(ctx.data_mut().table.push(owner)?)
                });
                Box::pin(async move {
                    let mut operation = take(accessor, resource?, ticket);
                    wait(&mut operation).await;
                    let owner = operation.owner.take().unwrap();
                    let resource = other_return(accessor, owner)?;
                    operation.trace.lock().unwrap().returned.push(ticket);
                    Ok((resource,))
                })
            },
        )
        .unwrap();
    linker
}
#[test]
fn async_resource_static_exports_reject_distinct_nominal_provider_owners() {
    enum Step {
        Pending(u32),
        Complete(Resource<HostCounter>),
    }
    for canonical in [false, true] {
        let original = compile_nominal(canonical);
        let observed = async_owned_result_stats::instrument(&async_ownership_stats::instrument(
            &canonical_stats::instrument(&original),
        ));
        assert!(observed.starts_with(&original));
        for (observe, bytes) in [(false, original), (true, observed)] {
            artifact(
                &format!("static-export-nominal-canonical-{canonical}-observed-{observe}"),
                &bytes,
            );
            let component = Component::new(engine(), &bytes).unwrap();
            let trace = Arc::new(Mutex::new(Trace::default()));
            let mut store = Store::new(
                engine(),
                State {
                    table: ResourceTable::new(),
                    trace: trace.clone(),
                    next: 1,
                    peak_rep: 0,
                },
            );
            store.set_fuel(100_000_000).unwrap();
            macro_rules! healthy { ($r:expr) => { match $r { Ok(v)=>v, Err(error)=>{drop(store);let s=trace.lock().unwrap();eprintln!("failed-nominal-static-store-consumed starts={:?} backing={:?} io={:?} live={:?}",s.starts,s.backing_drops,s.io_drops,s.live);panic!("nominal static failed after Store retirement: {error:#}");} } }; }
            let instance = healthy!(drive(
                nominal_linker(canonical).instantiate_async(&mut store, &component)
            ));
            let runs = ["service", "mirror"].map(|name| {
                let (_, parent) = instance.get_export(&mut store, None, name).unwrap();
                let (_, index) = instance
                    .get_export(&mut store, Some(&parent), "[static]marker.make")
                    .unwrap();
                instance
                    .get_typed_func::<(u64, u32), (Resource<HostCounter>,)>(&mut store, index)
                    .unwrap()
            });
            for scope in 0..16 {
                *trace.lock().unwrap() = Trace::default();
                store.set_fuel(100_000_000).unwrap();
                let value = [u64::MAX, (1u64 << 63) + 7, 9007199254740993, 0, 29][scope % 5];
                let result = drive(store.run_concurrent(async |accessor| {
                    let mut call = pin!(runs[scope % 2].call_concurrent(accessor, (value, 10)));
                    loop {
                        let next = std::future::poll_fn(|cx| {
                            match call.as_mut().poll(cx) {
                                Poll::Ready(result) => {
                                    return Poll::Ready(
                                        result.map(|(owner,)| Step::Complete(owner)),
                                    );
                                }
                                Poll::Pending => (),
                            }
                            let mut s = trace.lock().unwrap();
                            if let Some(ticket) = [10, 20, 30, 40]
                                .into_iter()
                                .find(|t| s.polled.contains(t) && !s.released.contains(t))
                            {
                                Poll::Ready(Ok(Step::Pending(ticket)))
                            } else {
                                s.wakers.push(cx.waker().clone());
                                Poll::Pending
                            }
                        })
                        .await?;
                        match next {
                            Step::Complete(owner) => break Ok::<_, wasmtime::Error>(owner),
                            Step::Pending(ticket) => {
                                accessor.with(|mut access| access.as_context_mut().gc(None))?;
                                let mut s = trace.lock().unwrap();
                                s.released.insert(ticket);
                                for w in s.wakers.drain(..) {
                                    w.wake();
                                }
                            }
                        }
                    }
                }))
                .and_then(|r| r);
                let owner = healthy!(result);
                assert!(owner.owned());
                let owner = healthy!(store.data_mut().table.delete(owner));
                {
                    let s = trace.lock().unwrap();
                    assert_eq!(
                        (owner.id, owner.value, (&*owner as *const Counter) as usize),
                        s.starts[&10]
                    );
                    assert_eq!(owner.value, value);
                    assert_eq!(
                        s.starts.keys().copied().collect::<Vec<_>>(),
                        [10, 20, 30, 40]
                    );
                    assert_eq!(s.canonical_drops, [s.starts[&20].0]);
                    assert_eq!(s.live.len(), 1);
                }
                drop(owner);
                healthy!(store.gc(None));
                assert!(store.data().table.is_empty());
                {
                    let s = trace.lock().unwrap();
                    assert!(s.live.is_empty());
                    assert_eq!(s.backing_drops.len(), 2);
                    assert_eq!(s.io_drops.len(), 4);
                    assert_eq!(s.polled.len(), 4);
                }
                if observe {
                    let f = instance
                        .get_typed_func::<(), (u64,)>(&mut store, "canonical-stats")
                        .unwrap();
                    assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    for (name, bound) in [("async-ownership-stats", 640), ("owned-result-stats", 4)]
                    {
                        let f = instance
                            .get_typed_func::<(), (u64,)>(&mut store, name)
                            .unwrap();
                        let n = healthy!(drive(f.call_async(&mut store, ()))).0;
                        assert_eq!(n & 0xffff_ffff, 0);
                        assert!(n >> 32 <= bound);
                    }
                    for i in 0..6 {
                        let name = if i == 0 {
                            "async-retirement-stats".into()
                        } else {
                            format!("async-retirement-stats-{i}")
                        };
                        let f = instance
                            .get_typed_func::<(), (u32,)>(&mut store, &name)
                            .unwrap();
                        assert_eq!(healthy!(drive(f.call_async(&mut store, ()))).0, 0);
                    }
                }
                assert!(store.data().peak_rep <= 3);
                println!(
                    "static-export-nominal canonical={canonical} observed={observe} scope={scope} export={} invalid-before-and-after-native=4 rejected-before-native=true exact-physical-main-owner=true separate-native-type-wrappers=2 backing-drops=2 operation-drops=4 checked-Pending-GC=4 checked-return-GC=1 live=0 native-slots<=4",
                    scope % 2
                );
            }
        }
    }
}
