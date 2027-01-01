//! Logical byte admission for synchronous preparation. Counters cover selected
//! allocations and are deliberately distinct from live heap or process RSS.
use super::Diagnostic;
use std::{cell::RefCell, ops::Range, path::Path, sync::OnceLock};
use suss_reader::{
    ParseError,
    forms::{Form, WorkMeter},
};

const MIB: usize = 1 << 20;

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub work_bytes: usize,
    pub resident_bytes: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            work_bytes: 512 * MIB,
            resident_bytes: 512 * MIB,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub source: usize,
    pub forms: usize,
    pub graph: usize,
    pub transport: usize,
    pub artifacts: usize,
    pub total: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Source,
    Forms,
    Graph,
    Transport,
    Artifacts,
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Forms => "reader forms and metadata",
            Self::Graph => "analysis graph",
            Self::Transport => "Macro transport",
            Self::Artifacts => "compiled artifacts",
        }
    }
}

pub(crate) fn setting(name: &str, default: usize) -> Result<usize, String> {
    match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => Ok(default),
        value => value
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|n| n.checked_mul(MIB))
            .filter(|n| *n != 0)
            .ok_or_else(|| format!("{name} must be a positive whole number of MiB")),
    }
}

fn configured() -> Result<Policy, String> {
    static SETTINGS: OnceLock<Result<Policy, String>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let default = Policy::default();
            Ok(Policy {
                work_bytes: setting("SUSS_COMPILER_MIB", default.work_bytes)?,
                resident_bytes: setting("SUSS_RESIDENT_MIB", default.resident_bytes)?,
            })
        })
        .clone()
}

struct Account {
    policy: Policy,
    used: Usage,
    explicit: bool,
}

thread_local! {
    static ACCOUNTS: RefCell<Vec<Account>> = const { RefCell::new(Vec::new()) };
}

pub(crate) struct Scope(bool);
impl Drop for Scope {
    fn drop(&mut self) {
        if self.0 {
            ACCOUNTS.with_borrow_mut(|items| items.pop());
        }
    }
}

impl Policy {
    /// Measure successful admissions, even if the operation returns an error.
    /// Nested calls must also fit the remaining budget of every parent.
    pub fn measure<T>(self, operation: impl FnOnce() -> T) -> (T, Usage) {
        ACCOUNTS.with_borrow_mut(|items| {
            items.push(Account {
                policy: self,
                used: Usage::default(),
                explicit: true,
            })
        });
        let _guard = Scope(true);
        let result = operation();
        let usage = ACCOUNTS.with_borrow(|items| items.last().unwrap().used.clone());
        (result, usage)
    }
}

pub(crate) fn operation() -> Result<Scope, Diagnostic> {
    ACCOUNTS.with_borrow_mut(|items| {
        if !items.is_empty() {
            return Ok(Scope(false));
        }
        let policy = configured().map_err(|message| Diagnostic {
            span: 0..0,
            message,
        })?;
        items.push(Account {
            policy,
            used: Usage::default(),
            explicit: false,
        });
        Ok(Scope(true))
    })
}

pub(crate) fn explicit() -> bool {
    ACCOUNTS.with_borrow(|items| items.iter().any(|item| item.explicit))
        || std::env::var_os("SUSS_COMPILER_MIB").is_some()
        || std::env::var_os("SUSS_RESIDENT_MIB").is_some()
        || std::env::var_os("SUSS_GC_MAX_MIB").is_some()
}

fn denial(stage: &str, used: usize, bytes: usize, limit: usize, span: Range<usize>) -> Diagnostic {
    Diagnostic {
        span,
        message: format!(
            "{stage} memory admission denied ({used} + {bytes} bytes exceeds {limit})"
        ),
    }
}

pub(crate) fn charge(stage: Stage, bytes: usize, span: Range<usize>) -> Result<(), Diagnostic> {
    ACCOUNTS.with_borrow_mut(|items| {
        for item in items.iter() {
            let limit = item.policy.work_bytes;
            if bytes > limit - item.used.total {
                return Err(denial(stage.name(), item.used.total, bytes, limit, span));
            }
        }
        for item in items {
            let usage = &mut item.used;
            usage.total += bytes;
            match stage {
                Stage::Source => usage.source += bytes,
                Stage::Forms => usage.forms += bytes,
                Stage::Graph => usage.graph += bytes,
                Stage::Transport => usage.transport += bytes,
                Stage::Artifacts => usage.artifacts += bytes,
            }
        }
        Ok(())
    })
}

pub(crate) fn resident<'a>(
    used: usize,
    mut modules: impl Iterator<Item = &'a [u8]>,
) -> Result<(), Diagnostic> {
    let _guard = operation()?;
    let bytes = modules
        .try_fold(0usize, |sum, m| sum.checked_add(m.len()))
        .ok_or_else(|| Diagnostic {
            span: 0..0,
            message: "Resident artifact size overflow".into(),
        })?;
    ACCOUNTS.with_borrow(|items| {
        for item in items {
            let limit = item.policy.resident_bytes;
            if used.checked_add(bytes).is_none_or(|total| total > limit) {
                return Err(denial("resident code", used, bytes, limit, 0..0));
            }
        }
        Ok(())
    })
}

/// Reject ClojureScript source, whose libraries Suss does not have.
pub fn check_source_kind(path: &Path) -> Result<(), String> {
    if path.extension().is_some_and(|extension| extension == "cljs") {
        return Err("Suss doesn't compile ClojureScript source. Use a .cljc or .sus file".into());
    }
    Ok(())
}

/// Check each chunk before growing the source buffer in case the
/// input is a pipe or the file grows after metadata was read.
pub fn read_source(path: &Path) -> std::io::Result<String> {
    use std::io::{Error, Read};
    check_source_kind(path).map_err(Error::other)?;
    let _guard = operation().map_err(Error::other)?;
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = match file.read(&mut buffer) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            break;
        }
        charge(Stage::Source, n, bytes.len()..bytes.len() + n).map_err(Error::other)?;
        bytes.try_reserve(n).map_err(Error::other)?;
        bytes.extend_from_slice(&buffer[..n]);
    }
    String::from_utf8(bytes).map_err(Error::other)
}

pub fn read_forms(
    source: &str,
    meter: Option<&mut WorkMeter<'_>>,
) -> Result<Vec<Form>, ParseError> {
    fn parse(error: Diagnostic) -> ParseError {
        ParseError {
            span: error.span,
            message: error.message,
            expected: vec![],
        }
    }
    let _guard = operation().map_err(parse)?;
    // A UTF-8 source snapshot plus space for UTF-16 literal payloads.
    charge(
        Stage::Source,
        source.len().saturating_mul(3),
        0..source.len(),
    )
    .map_err(parse)?;
    suss_reader::forms::read_forms_with_admission(source, meter, &mut |offset, count| {
        let bytes = count.checked_mul(size_of::<Form>()).ok_or_else(|| {
            parse(Diagnostic {
                span: offset..offset,
                message: "Reader form size overflow".into(),
            })
        })?;
        charge(Stage::Forms, bytes, offset..offset).map_err(parse)
    })
}

#[cfg(all(suss_host, target_pointer_width = "64"))]
const GC_HEAP_GUARD: u64 = 4 << 30;

#[cfg(suss_host)]
pub(crate) fn configure_heap(config: &mut wasmtime::Config, initial: u64) -> Result<(), String> {
    let maximum = setting("SUSS_GC_MAX_MIB", 1024 * MIB)? as u64;
    if maximum < initial {
        return Err("SUSS_GC_MAX_MIB must cover SUSS_GC_INITIAL_MIB".into());
    }
    config
        .gc_heap_reservation(maximum)
        .gc_heap_reservation_for_growth(0)
        .gc_heap_may_move(false);
    // A heap reference is a 32-bit index. With 4 GiB of inaccessible address
    // space after the reservation, any index lands in the heap or faults, so
    // wasmtime omits the bounds check it otherwise compiles before every
    // object access (#801). The guard is address space only: it adds no
    // resident memory and leaves the maximum above unchanged. Wasmtime
    // reserves the guard on both sides of each Store's heap, so a process
    // with a limit on its address space keeps the bounds checks instead.
    #[cfg(target_pointer_width = "64")]
    if !address_space_limited() {
        config.gc_heap_guard_size(GC_HEAP_GUARD);
    }
    Ok(())
}

/// Whether the process has a soft limit on its address space (`ulimit -v`).
#[cfg(all(suss_host, target_pointer_width = "64"))]
fn address_space_limited() -> bool {
    #[cfg(target_os = "linux")]
    return std::fs::read_to_string("/proc/self/limits").is_ok_and(|limits| address_space_limit(&limits));
    #[cfg(not(target_os = "linux"))]
    false
}

/// The soft `Max address space` entry of Linux's `/proc/self/limits`.
#[cfg(any(test, all(suss_host, target_os = "linux", target_pointer_width = "64")))]
fn address_space_limit(limits: &str) -> bool {
    limits
        .lines()
        .find_map(|line| line.strip_prefix("Max address space"))
        .and_then(|rest| rest.split_whitespace().next())
        .is_some_and(|soft| soft != "unlimited")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_finite_address_space_limit_is_read_from_proc_limits() {
        let limits = |soft: &str| format!(
            "Limit                     Soft Limit           Hard Limit           Units     \n\
             Max cpu time              unlimited            unlimited            seconds   \n\
             Max address space         {soft:<20} unlimited            bytes     \n\
             Max file locks            unlimited            unlimited            locks     \n");
        assert!(super::address_space_limit(&limits("17179869184")));
        assert!(!super::address_space_limit(&limits("unlimited")));
        assert!(!super::address_space_limit("Max cpu time unlimited unlimited seconds\n"));
    }
}
