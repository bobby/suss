//! One in-process request. The middleware and its explicit downstream service
//! share a resource table so the canonical request can move exactly once.
use super::{Grants, HttpRequest};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use std::{io::Write, sync::Arc};
use wasmtime::{
    Engine, Store,
    component::{Linker, Resource, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use wasmtime_wasi_http::{
    Error, RequestOptions, WasiBody, WasiHttpCtx, WasiHttpCtxView, WasiHttpHooks, WasiHttpView,
    p3::{
        self, Request,
        bindings::{Service, ServicePre},
    },
};

pub(super) const HANDLER: &str = "wasi:http/handler@0.3.1";

pub(super) struct Host {
    wasi: WasiCtx,
    http: WasiHttpCtx,
    table: ResourceTable,
    hooks: LocalOnly,
    downstream: Option<Arc<Service>>,
}

impl WasiView for Host {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl WasiHttpView for Host {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView {
            ctx: &mut self.http,
            table: &mut self.table,
            hooks: &mut self.hooks,
        }
    }
}

struct LocalOnly;
type Transfer = Box<dyn Future<Output = Result<(), Error>> + Send>;
type Outgoing = Result<(http::Response<WasiBody>, Transfer), Error>;

impl WasiHttpHooks for LocalOnly {
    fn send_request(
        &mut self,
        _: http::Request<WasiBody>,
        _: Option<RequestOptions>,
        _: Transfer,
    ) -> Box<dyn Future<Output = Outgoing> + Send> {
        Box::new(async { Err(Error::HttpRequestDenied) })
    }
}

pub(super) fn run(
    engine: &Engine,
    path: &str,
    request: &HttpRequest,
    grants: &Grants,
) -> Result<(), String> {
    if !request.path.starts_with('/') || request.path.contains('#') {
        return Err("--http expects an absolute request path, optionally with a query".into());
    }
    let input = http::Request::builder()
        .uri(format!("http://localhost{}", request.path))
        .body(Empty::<Bytes>::new())
        .map_err(|e| format!("Invalid --http path: {e}"))?;
    let mut wasi = WasiCtxBuilder::new();
    super::configure_grants(&mut wasi, grants)?;
    let mut store = Store::new(
        engine,
        Host {
            wasi: wasi.build(),
            table: ResourceTable::new(),
            http: WasiHttpCtx::new(),
            hooks: LocalOnly,
            downstream: None,
        },
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Cannot start HTTP runtime: {e}"))?;
    runtime
        .block_on(async {
            // Check both link graphs before permitting either initializer.
            let entry = prepare(engine, path, request.next.is_some())?;
            if let Some(next) = &request.next {
                let downstream = prepare(engine, next, false)?
                    .instantiate_async(&mut store)
                    .await?;
                store.data_mut().downstream = Some(Arc::new(downstream));
            }
            let service = entry.instantiate_async(&mut store).await?;
            let (req, io) = Request::from_http(&mut store.data_mut().hooks, input);
            store
                .run_concurrent(async |cx| {
                    let handle = async {
                        let res = service.handle(cx, req).await?.map_err(|e| {
                            wasmtime::Error::msg(format!("HTTP handler returned {e:?}"))
                        })?;
                        let res = cx.with(|store| res.into_http(store, async { Ok(()) }))?;
                        let mut out = std::io::stdout();
                        writeln!(out, "HTTP {}", res.status())?;
                        let mut body = res.into_body();
                        while let Some(frame) = body.frame().await {
                            if let Ok(bytes) = frame?.into_data() {
                                out.write_all(&bytes)?;
                            }
                        }
                        out.flush()?;
                        wasmtime::error::Ok(())
                    };
                    let transfer = async { io.await.map_err(wasmtime::Error::from) };
                    futures::try_join!(handle, transfer)?;
                    wasmtime::error::Ok(())
                })
                .await??;
            wasmtime::error::Ok(())
        })
        .map_err(|e| format!("HTTP invocation failed: {e:#}"))
}

fn prepare(engine: &Engine, path: &str, has_next: bool) -> wasmtime::Result<ServicePre<Host>> {
    let bytes = std::fs::read(path)
        .map_err(|e| wasmtime::Error::msg(format!("Cannot read {path}: {e}")))?;
    let (component, modules) = suss_compile::build_cache::linked_component(engine, &bytes)?;
    if component.get_export_index(None, HANDLER).is_none() {
        wasmtime::bail!("{path} does not export {HANDLER}");
    }
    let middleware = component
        .component_type()
        .imports(engine)
        .any(|(name, _)| name == HANDLER);
    if middleware && !has_next {
        wasmtime::bail!("{path} imports {HANDLER}, supply --next SERVICE");
    }
    if has_next && !middleware {
        wasmtime::bail!("--next requires a middleware component that imports {HANDLER}");
    }
    let mut linker = linker(engine, has_next)?;
    for (name, module) in modules {
        linker.root().module(&name, &module)?;
    }
    ServicePre::new(linker.instantiate_pre(&component)?)
}

pub(super) fn linker(engine: &Engine, has_next: bool) -> wasmtime::Result<Linker<Host>> {
    let mut linker = Linker::<Host>::new(engine);
    wasmtime_wasi::p3::add_to_linker(&mut linker)?;
    p3::add_to_linker(&mut linker)?;
    if has_next {
        linker.instance(HANDLER)?.func_wrap_concurrent(
            "handle",
            move |cx, (req,): (Resource<Request>,)| {
                Box::pin(async move {
                    let service = cx
                        .with(|mut store| store.data_mut().downstream.clone())
                        .ok_or_else(|| wasmtime::Error::msg("No downstream HTTP handler"))?;
                    Ok((service.wasi_http_handler().call_handle(cx, req).await?,))
                })
            },
        )?;
    }
    Ok(linker)
}
