use super::{Arc, Basis, Mutex, Reply, Running, Value, json};
use crate::repl_sources::lookup;
use suss_compile::{
    portable_macros::CompiledMacros,
    portable_repl,
    portable_session::{Session as Runtime, SessionOptions},
};

pub(super) const OPS: &[&str] = &[
    "eval",
    "load-file",
    "completions",
    "complete",
    "lookup",
    "info",
    "suss/source",
    "macroexpand",
    "ns-list",
    "ns-vars",
    "suss/test",
];

pub(super) fn describe() -> Value {
    let mut ops = json!({});
    for op in OPS
        .iter()
        .chain(["describe", "ls-sessions", "clone", "close", "interrupt"].iter())
    {
        ops[*op] = json!({});
    }
    json!({"ops":ops,"versions":{"suss":{"version-string":env!("CARGO_PKG_VERSION")}}})
}

pub(super) struct Session {
    runtime: Runtime,
    macros: CompiledMacros,
    destination: Arc<Mutex<Option<Reply>>>,
}

impl Session {
    pub(super) fn new(basis: &Basis) -> Result<Self, String> {
        let mut runtime = Runtime::new_repl_with_options(SessionOptions {
            source_paths: basis.paths(),
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        let mut macros = CompiledMacros::new().map_err(|e| e.to_string())?;
        crate::apply_repl_fuel_limits(&mut runtime, &mut macros, None, None);
        let destination = Arc::<Mutex<Option<Reply>>>::default();
        let current = destination.clone();
        runtime
            .redirect_stdout(Arc::new(move |chunk| {
                if !chunk.is_empty() {
                    if let Some(reply) = current.lock().unwrap().as_ref() {
                        reply.send(json!({"out":chunk}))?;
                    }
                }
                Ok(())
            }))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            runtime,
            macros,
            destination,
        })
    }

    pub(super) fn running(&self, id: Value) -> Running {
        Running {
            id,
            runtime: self.runtime.interrupt_handle(),
            macros: self.macros.interrupt_handle(),
            interrupted: false,
        }
    }

    pub(super) fn apply(
        &mut self,
        basis: &Basis,
        reply: &Reply,
        msg: &Value,
    ) -> Result<Value, String> {
        *self.destination.lock().unwrap() = Some(reply.clone());
        let result = self.operation(basis, msg);
        self.destination.lock().unwrap().take();
        result
    }

    fn operation(&mut self, basis: &Basis, msg: &Value) -> Result<Value, String> {
        let op = msg["op"].as_str().ok_or("missing op")?;
        let current = self.runtime.current_namespace();
        let ns = msg["ns"].as_str().unwrap_or(&current);
        let text = |key: &str| msg[key].as_str().ok_or_else(|| format!("missing {key}"));
        let symbol = || {
            let sym = msg["sym"]
                .as_str()
                .or_else(|| msg["symbol"].as_str())
                .ok_or("missing sym")?;
            Ok::<String, String>(if sym.contains('/') {
                sym.into()
            } else {
                format!("{ns}/{sym}")
            })
        };
        match op {
            "eval" | "macroexpand" | "load-file" => {
                if ns != current {
                    self.runtime
                        .enter_namespace(ns)
                        .map_err(|e| e.to_string())?;
                }
                let result = match op {
                    "load-file" => portable_repl::evaluate_script_compiled(
                        &mut self.runtime,
                        &mut self.macros,
                        text("file")?,
                        msg["file-path"].as_str().map(Into::into),
                    ),
                    "macroexpand" => {
                        let code = text("code")?;
                        let expansion = if msg["expander"] == "macroexpand-1" {
                            "macroexpand-1"
                        } else {
                            "macroexpand"
                        };
                        portable_repl::evaluate_compiled(
                            &mut self.runtime,
                            &mut self.macros,
                            &format!("({expansion} '{code})"),
                        )
                    }
                    _ => portable_repl::evaluate_compiled(
                        &mut self.runtime,
                        &mut self.macros,
                        text("code")?,
                    ),
                }
                .map_err(|e| {
                    portable_repl::repl_error_display(&mut self.runtime, &self.macros, &e)
                })?;
                Ok(if op == "macroexpand" {
                    json!({"expansion":result})
                } else {
                    json!({"value":result,"ns":self.runtime.current_namespace()})
                })
            }
            "ns-list" => {
                Ok(json!({"ns-list":lookup(basis,":complete","")?.lines().collect::<Vec<_>>()}))
            }
            "ns-vars" => Ok(
                json!({"ns-vars":lookup(basis,":complete",&format!("{ns}/"))?.lines().filter_map(|v|v.split_once('/').map(|(_,n)|n)).collect::<Vec<_>>()}),
            ),
            "complete" | "completions" => {
                let prefix = msg["prefix"]
                    .as_str()
                    .or_else(|| msg["symbol"].as_str())
                    .unwrap_or("");
                let mut candidates = Vec::new();
                if let Ok(names) = lookup(basis, ":complete", prefix) {
                    for name in names.lines() {
                        candidates.push(json!({"candidate":name,"type":if name.contains('/'){"var"}else{"namespace"}}));
                    }
                }
                if !prefix.contains('/') {
                    if let Ok(vars) = lookup(basis, ":complete", &format!("{ns}/{prefix}")) {
                        for name in vars
                            .lines()
                            .filter_map(|s| s.split_once('/').map(|(_, v)| v))
                        {
                            candidates.push(json!({"candidate":name,"ns":ns,"type":"var"}));
                        }
                    }
                }
                if let Some(world) = msg["world"].as_str() {
                    for d in basis.completions(world, prefix)?.imports.values() {
                        candidates
                            .push(json!({"candidate":d.var,"type":"function","doc":d.declaration}));
                    }
                }
                Ok(json!({"completions":candidates}))
            }
            "info" | "lookup" | "suss/source" => {
                let qualified = symbol()?;
                let (namespace, name) = qualified
                    .split_once('/')
                    .ok_or("expected qualified symbol")?;
                let doc = if let Some(world) = msg["world"].as_str() {
                    let view = basis.completions(world, &qualified)?;
                    let d = view
                        .imports
                        .values()
                        .find(|v| v.var == qualified)
                        .ok_or("missing WIT import")?;
                    format!("{} {}\n{}", view.package, view.world, d.declaration)
                } else {
                    lookup(
                        basis,
                        if op == "suss/source" {
                            ":source"
                        } else {
                            ":doc"
                        },
                        &qualified,
                    )?
                };
                if op == "suss/source" {
                    return Ok(json!({"source":doc}));
                }
                let info = json!({"ns":namespace,"name":name,"doc":doc});
                Ok(if op == "lookup" {
                    json!({"info":info})
                } else {
                    info
                })
            }
            "suss/test" => {
                if !crate::test_runner::simple(ns) {
                    return Err("invalid test namespace".into());
                }
                let (cases, output) =
                    crate::test_runner::probe(&basis.paths(), ns, Some(1_000_000_000), None)?;
                if cases.is_empty() {
                    return Err("empty test selection".into());
                }
                let passed: u64 = cases.iter().map(|(_, n, _)| n).sum();
                let failed: usize = cases.iter().map(|(_, _, p)| p.len()).sum();
                Ok(
                    json!({"summary":{"test":cases.len(),"pass":passed,"problems":failed},"cases":cases,"out":output}),
                )
            }
            _ => Err("unknown op".into()),
        }
    }
}
