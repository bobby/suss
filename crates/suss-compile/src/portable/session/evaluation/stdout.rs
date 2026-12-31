//! Native output is an explicit host capability. Formatting and
//! *out* and *err* dispatch are compiled Suss, including user-supplied IWriter methods.
use crate::portable_session::{OutputSink, gc::*};
use super::*;
use std::io::Write;

impl SessionHost<'_> {
    /// Where this session prints, if it was granted output.
    pub(crate) fn output(&self) -> (Option<OutputSink>, Option<OutputSink>) {
        let state = registry_lock(&self.compiler);
        (state.stdout.clone(), state.stderr.clone())
    }

    pub(crate) fn redirect(&mut self, (stdout, stderr): (Option<OutputSink>, Option<OutputSink>)) -> Result<(), SessionError> {
        if let Some(output) = stdout { self.redirect_stdout(output)?; }
        if let Some(output) = stderr { self.redirect_stderr(output)?; }
        Ok(())
    }

    /// Drop what this session prints until the result is dropped. Macros use it
    /// for code that the program itself also runs, and prints from.
    pub(crate) fn mute(&self) -> Muted {
        let muted = registry_lock(&self.compiler).muted.clone();
        muted.fetch_add(1, Ordering::SeqCst);
        Muted(muted)
    }

    /// Grant stdout and stderr to this session and its subsequent resets.
    pub fn inherit_stdio(&mut self) -> Result<(), SessionError> {
        self.redirect_stderr(standard_error())?;
        self.redirect_stdout(std::sync::Arc::new(|chunk| {
            let mut out = std::io::stdout().lock();
            if chunk.is_empty() { out.flush() } else { out.write_all(chunk.as_bytes()) }
        }))
    }

    pub fn redirect_stdout(&mut self, output: OutputSink) -> Result<(), SessionError> {
        self.install_output("*print-fn*", output.clone())?;
        registry_lock(&self.compiler).stdout = Some(output);
        Ok(())
    }

    pub fn redirect_stderr(&mut self, output: OutputSink) -> Result<(), SessionError> {
        self.install_output("*print-err-fn*", output.clone())?;
        registry_lock(&self.compiler).stderr = Some(output);
        Ok(())
    }

    /// Make `destination` the root of one of core's output functions.
    fn install_output(&mut self, name: &str, destination: OutputSink) -> Result<(), SessionError> {
        if !self.bootstrap_core {
            return Err(wasmtime::Error::msg("Output requires a bootstrapped session").into());
        }
        let target = self.core_cell(name)?;
        let muted = registry_lock(&self.compiler).muted.clone();
        let runtime = self.runtime;
        let mut scope = RootScope::new(&mut self.store);
        let constructor = runtime.get_func(&mut scope, "closure-new").unwrap();
        let parameter = constructor.ty(&scope).params().nth(1).unwrap();
        let wasmtime::HeapType::ConcreteFunc(invoke) = parameter.unwrap_ref().heap_type() else {
            return Err(wasmtime::Error::msg("Unexpected output closure signature").into());
        };
        let failure = runtime.get_global(&mut scope, "sentinel-false").unwrap();
        let sink = Func::try_new(
            &mut scope,
            invoke.clone(),
            move |mut caller, args, results| {
                let arguments = args[1].unwrap_anyref().unwrap().rooted_array(&mut caller)?.unwrap();
                let written = if muted.load(Ordering::SeqCst) > 0 {
                    true
                } else if arguments.len(&caller)? == 1 {
                    let text = arguments.rooted_get(&mut caller, 0)?;
                    write_text(caller.as_context_mut(), text, &destination)?
                } else {
                    false
                };
                results[0] = if written {
                    Val::null_any_ref()
                } else {
                    failure.get(&mut caller).to_rooted(&mut caller)?
                };
                Ok(())
            },
        )?;
        let mut closure = [Val::null_any_ref()];
        constructor.call_rooted(
            &mut scope,
            &[
                Val::null_any_ref(),
                Val::FuncRef(Some(sink)),
                Val::I32(1),
                Val::I32(1),
            ],
            &mut closure,
        )?;
        let cell = target.get(&mut scope).to_rooted(&mut scope)?;
        runtime.get_func(&mut scope, "binding-set").unwrap().call_rooted(
            &mut scope,
            &[cell, closure[0]],
            &mut [],
        )?;
        Ok(())
    }
}

pub(crate) struct Muted(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl Drop for Muted {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::SeqCst); }
}

pub(crate) fn standard_error() -> OutputSink {
    std::sync::Arc::new(|chunk| {
        let mut err = std::io::stderr().lock();
        if chunk.is_empty() { err.flush() } else { err.write_all(chunk.as_bytes()) }
    })
}

fn write_text(mut store: StoreContextMut<'_, ()>, value: Val, output: &OutputSink) -> wasmtime::Result<bool> {
    let Some(text) = value
        .unwrap_anyref()
        .and_then(|v| v.rooted_array(&mut store).ok().flatten())
    else {
        return Ok(false);
    };
    if !matches!(text.ty(&store)?.element_type(), wasmtime::StorageType::I16) {
        return Ok(false);
    }
    if text.len(&store)? == 0 {
        return Ok(output("").is_ok());
    }
    let units = text.elems(&mut store)?.map(|unit| unit.unwrap_i32() as u16);
    let mut buffer = String::with_capacity(4096);
    for scalar in char::decode_utf16(units) {
        buffer.push(scalar.unwrap_or(char::REPLACEMENT_CHARACTER));
        if buffer.len() >= 4092 {
            if output(&buffer).is_err() {
                return Ok(false);
            }
            buffer.clear();
        }
    }
    Ok(output(&buffer).is_ok())
}
