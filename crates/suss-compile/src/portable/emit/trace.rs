//! Source lines of a session fragment's functions, for error reports.
//!
//! A backtrace frame gives its function's name and the offset of its code, so
//! the table of lines travels in the name: the source name of the function
//! (absent for a top-level form), the file (empty for typed input), then
//! `offset:line` pairs in order, each covering the code up to the next.
//!
//! The session reads a location when an exception is first thrown
//! (`session/thrown.rs`). `finally`, `binding`, lazy sequences and object
//! methods all catch one to clean up and throw it again, so the backtrace of
//! the uncaught exception would name the last of those instead.
use crate::portable::SourceOrigin;

const SEPARATOR: char = '\u{1}';

pub(super) fn encode(function: Option<&str>, origin: &SourceOrigin, positions: &[(usize, usize)]) -> Option<String> {
    let mut lines = String::new();
    let mut last = None;
    for &(offset, start) in positions {
        let Some(position) = origin.position(start) else { continue };
        if last != Some(position.line) {
            last = Some(position.line);
            lines.push_str(&format!("{offset}:{} ", position.line));
        }
    }
    last?;
    let path = origin.path().map(|path| path.display().to_string()).unwrap_or_default();
    let function = function.map_or("top level", |name| if name.is_empty() { "fn" } else { name });
    Some(format!("{function}{SEPARATOR}{path}{SEPARATOR}{lines}"))
}

/// Where the innermost frame of source code was: `demo/f (src/demo.clj:3)`.
#[cfg(suss_host)]
pub(crate) fn location(backtrace: &wasmtime::WasmBacktrace) -> Option<String> {
    backtrace.frames().iter().find_map(|frame| {
        let mut parts = frame.func_name()?.split(SEPARATOR);
        let (function, path, lines) = (parts.next()?, parts.next()?, parts.next()?);
        let offset = frame.func_offset()?;
        let line = lines.split(' ').filter_map(|pair| {
            let (start, line) = pair.split_once(':')?;
            Some((start.parse::<usize>().ok()?, line))
        }).take_while(|(start, _)| *start <= offset).last()?.1;
        Some(if path.is_empty() { format!("{function} (line {line})") } else { format!("{function} ({path}:{line})") })
    })
}
