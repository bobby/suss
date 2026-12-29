//! Shared engine and guest heap configuration.
use super::*;

/// Select wasmtime's GC collector for every Suss engine (ADR-0003,
/// "Collector"): copying by default, set explicitly because
/// `Collector::Auto` may change; `SUSS_GC=null` opts in to the null
/// collector, which never frees and traps when the heap is full, for
/// short-lived runs. Deferred reference counting is not offered: it cannot
/// collect cycles.
pub fn configure_collector(config: &mut Config) -> Result<(), String> {
    let (collector, initial) =
        collector_settings(std::env::var("SUSS_GC"), std::env::var("SUSS_GC_INITIAL_MIB"))?;
    config.collector(collector);
    config.gc_heap_initial_size(initial);
    crate::portable::memory::configure_heap(config, initial)?;
    Ok(())
}
/// The collector and initial heap bytes that `SUSS_GC` and
/// `SUSS_GC_INITIAL_MIB` select.
pub(super) fn collector_settings(
    gc: Result<String, std::env::VarError>,
    initial: Result<String, std::env::VarError>,
) -> Result<(wasmtime::Collector, u64), String> {
    use std::env::VarError::NotPresent;
    let collector = match gc.as_deref() {
        Err(NotPresent) | Ok("copying") => wasmtime::Collector::Copying,
        Ok("null") => wasmtime::Collector::Null,
        Ok(other) => return Err(format!("SUSS_GC must be copying or null, not {other:?}")),
        Err(_) => return Err("SUSS_GC must be copying or null".into()),
    };
    let initial = match initial.as_deref() {
        Err(NotPresent) => GC_HEAP_INITIAL_SIZE,
        Ok(text) => match text.parse::<u64>() {
            Ok(mib) if mib <= 1 << 20 => mib << 20,
            _ => return Err(format!("SUSS_GC_INITIAL_MIB must be a size in MiB, not {text:?}")),
        },
        Err(_) => return Err("SUSS_GC_INITIAL_MIB must be a size in MiB".into()),
    };
    Ok((collector, initial))
}
/// Each store's initial GC heap, unless `SUSS_GC_INITIAL_MIB` sets it.
/// wasmtime 49 grows the heap only when a collection frees too little, so a
/// heap that live data nearly fills is collected every few allocations;
/// starting larger avoids that up to the initial size, at the cost of peak
/// RSS (ADR-0003).
pub const GC_HEAP_INITIAL_SIZE: u64 = 64 << 20;
pub(super) fn engine() -> Result<Engine, SessionError> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            configure_collector(&mut config)?;
            config
                .wasm_gc(true)
                .wasm_function_references(true)
                .wasm_tail_call(true)
                .wasm_exceptions(true)
                .wasm_component_model_implements(true)
                // An error's location is its innermost source frame, which
                // many core frames can precede.
                .wasm_backtrace_max_frames(std::num::NonZeroUsize::new(256))
                .consume_fuel(true)
                .epoch_interruption(true);
            Engine::new(&config).map_err(|error| error.to_string())
        })
        .clone()
        .map_err(|message| SessionError::Host(wasmtime::Error::msg(message)))
}
