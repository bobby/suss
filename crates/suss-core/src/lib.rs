//! Suss Core - host-side source data shared by the reader and compiler
//!
//! `Symbol` and `Keyword` name things in the reader's `forms` syntax tree and
//! throughout the compiler. `Edn`, `Tagged` and `Number` are the data model of
//! the legacy chumsky EDN parser in `suss-reader`, which reads `deps.sus`
//! project configuration (`suss_compile::SussConfig`), and of the compile
//! crate's conformance and oracle test harnesses. Compiled programs use
//! the GC runtime's values, not these types.

mod edn;
mod number;

pub use edn::{Edn, Keyword, Symbol, Tagged};
pub use number::Number;
