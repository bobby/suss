use super::{Active, Arc, Basis, Mutex, Project, Reply, Running, Value, json, locate};
use crate::repl_sources::{answer, lookup, prepare};
use suss_compile::{
    portable::memory,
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
    pub(super) fn new(project: &Project) -> Result<Self, String> {
        let mut runtime = Runtime::new_repl_with_options(SessionOptions {
            source_paths: project.basis.paths(),
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        let mut macros = CompiledMacros::new().map_err(|e| e.to_string())?;
        if let Some(graph) = &project.graph {
            graph.install(&mut runtime, None)?;
        }
        crate::apply_repl_fuel_limits(&mut runtime, &mut macros, None, None);
        let destination = Arc::<Mutex<Option<Reply>>>::default();
        let send = |key: &'static str| {
            let current = destination.clone();
            Arc::new(move |chunk: &str| {
                if !chunk.is_empty() {
                    if let Some(reply) = current.lock().unwrap().as_ref() {
                        reply.send(json!({key: chunk}))?;
                    }
                }
                Ok(())
            })
        };
        runtime
            .redirect_stdout(send("out"))
            .and_then(|()| runtime.redirect_stderr(send("err")))
            .and_then(|()| macros.print_with(&runtime))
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
            handles: vec![
                self.runtime.interrupt_handle(),
                self.macros.interrupt_handle(),
            ],
            interrupted: false,
            attached: None,
        }
    }

    pub(super) fn apply(
        &mut self,
        project: &Project,
        reply: &Reply,
        msg: &Value,
        active: &Mutex<Active>,
    ) -> Result<Value, String> {
        *self.destination.lock().unwrap() = Some(reply.clone());
        let result = self.operation(project, msg, active);
        self.destination.lock().unwrap().take();
        result
    }

    fn operation(
        &mut self,
        project: &Project,
        msg: &Value,
        active: &Mutex<Active>,
    ) -> Result<Value, String> {
        let basis = &project.basis;
        let op = msg["op"].as_str().ok_or("missing op")?;
        let current = self.runtime.current_namespace();
        let ns = msg["ns"].as_str().unwrap_or(&current);
        let text = |key: &str| msg[key].as_str().ok_or_else(|| format!("missing {key}"));
        let symbol = || {
            let sym = msg["sym"]
                .as_str()
                .or_else(|| msg["symbol"].as_str())
                .ok_or("missing sym")?;
            Ok::<String, String>(locate::qualify(basis, ns, sym))
        };
        match op {
            "eval" | "macroexpand" | "load-file" => {
                if ns != current {
                    self.runtime
                        .enter_namespace(ns)
                        .map_err(|e| e.to_string())?;
                }
                if op == "load-file" && let Some(path) = msg["file-path"].as_str() {
                    memory::check_source_kind(std::path::Path::new(path))?;
                }
                if op == "eval" {
                    let forms = memory::read_forms(text("code")?, None).unwrap_or_default();
                    if let Some(found) = answer(basis, &self.runtime, &forms)? {
                        let output = format!("{found}\n");
                        return Ok(
                            json!({"out":output,"value":"nil","ns":self.runtime.current_namespace()}),
                        );
                    }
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
                            // Code may end in a comment.
                            &format!("({expansion} '{code}\n)"),
                        )
                    }
                    _ => {
                        let code = text("code")?;
                        prepare(&mut self.runtime, &mut self.macros, code).and_then(|qualified| {
                            let code = qualified.as_deref().unwrap_or(code);
                            portable_repl::evaluate_compiled(&mut self.runtime, &mut self.macros, code)
                        })
                    }
                }
                .map_err(|e| {
                    let text =
                        portable_repl::repl_error_display(&mut self.runtime, &self.macros, &e);
                    match msg["file-path"].as_str().filter(|_| op == "load-file") {
                        Some(path) if !text.contains(path) => format!("{path}: {text}"),
                        _ => text,
                    }
                });
                // As in Clojure, loading a file keeps the caller's namespace.
                if op == "load-file" {
                    self.runtime
                        .enter_namespace(ns)
                        .map_err(|e| e.to_string())?;
                }
                let result = result?;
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
                Ok(json!({"completions":locate::completions(basis, ns, prefix)?}))
            }
            "suss/source" => Ok(json!({"source":lookup(basis, ":source", &symbol()?)?})),
            // Editors probe arbitrary text, so a miss is a status, not an error.
            "info" => Ok(locate::info(basis, &symbol()?)
                .unwrap_or_else(|_| json!({"status":["no-info","done"]}))),
            "lookup" => Ok(locate::info(basis, &symbol()?).map_or_else(
                |_| json!({"status":["lookup-error","done"]}),
                |info| json!({"info":info}),
            )),
            "suss/test" => {
                if !crate::test_runner::simple(ns) {
                    return Err("invalid test namespace".into());
                }
                let (cases, output) = crate::test_runner::probe(
                    &basis.paths(),
                    ns,
                    Some(1_000_000_000),
                    None,
                    project.graph.clone(),
                    Some(&|handles| active.lock().unwrap().attach(handles)),
                )?;
                let tests = crate::test_runner::count(&cases);
                let passed: u64 = cases.iter().map(|(_, n, _)| n).sum();
                let failed: usize = cases.iter().map(|(_, _, p)| p.len()).sum();
                if tests == 0 && failed == 0 {
                    return Err("empty test selection".into());
                }
                Ok(
                    json!({"summary":{"test":tests,"pass":passed,"problems":failed},"cases":cases,"out":output}),
                )
            }
            _ => Err("unknown op".into()),
        }
    }
}
