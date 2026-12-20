//! Suss Reader - S-expression parser for the Suss language
//!
//! `forms` provides portable source syntax with byte spans, binary64 and UTF-16;
//! the compiler reads all source through it. The legacy chumsky EDN API
//! (`parse`, `parse_all`) now only reads `deps.sus` project configuration, the
//! compile crate's conformance corpora and the optional wasm `component`
//! export. Neither API claims full upstream reader support.

mod parser;
pub mod forms;
pub mod edn;
pub mod instant;
pub mod uuid;

#[cfg(all(feature = "component", target_family = "wasm"))]
mod component;

// Re-export core types
pub use suss_core::{Edn, Keyword, Number, Symbol};

pub use parser::{parse, parse_all, ParseError, ParserState};

/// Re-export span type
pub use chumsky::span::SimpleSpan as Span;

/// Checked Java-pattern source data for the portable compiler reader.
pub mod pattern;
