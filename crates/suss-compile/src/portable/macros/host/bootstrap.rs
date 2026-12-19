//! Install the ordinary compiled macros shared by sessions and AOT.
use super::*;

pub(super) const NAMES: [&str; 38] = [
    "->>",
    "assert",
    "defmethod",
    "defmulti",
    "defn",
    "defrecord",
    "delay",
    "doseq",
    "lazy-seq",
    "vswap!",
    "when-let",
    "if-some",
    "when-some",
    "with-precision",
    "case",
    "comment",
    "defn-",
    "while",
    "when-first",
    "lazy-cat",
    "some->",
    "some->>",
    "cond->",
    "cond->>",
    "condp",
    "for",
    "amap",
    "areduce",
    "doto",
    "..",
    "memfn",
    "extend-protocol",
    "with-out-str",
    "dotimes",
    "divide",
    "unsafe-bit-and",
    "unchecked-max",
    "unchecked-min",
];

pub(super) fn install(macros: &mut MacroHost<'_>) -> Result<(), SessionError> {
    macros.enter_namespace("suss.core")?;
    macros.define(crate::portable_defn::SOURCE)?;
    macros.define(crate::portable_when_let::SOURCE)?;
    macros.define(crate::portable_core_macros::IF_SOME)?;
    macros.define(crate::portable_core_macros::WHEN_SOME)?;
    macros.define(crate::portable_lazy_seq::SOURCE)?;
    macros.define(crate::portable_state_macros::DELAY)?;
    macros.define(crate::portable_state_macros::VSWAP)?;
    macros.define(crate::portable_state_macros::WITH_PRECISION)?;
    macros.define_compiler_macro(crate::portable_state_macros::CASE)?;
    macros.define(crate::portable_core_macros::DOSEQ)?;
    macros.define(crate::portable_core_macros::THREAD_LAST)?;
    macros.define(crate::portable_core_macros::DEFMULTI)?;
    macros.define(crate::portable_core_macros::DEFMETHOD)?;
    macros.define(crate::portable_core_macros::ASSERT)?;
    // Parse the licensed source as one file, retaining the original
    // spans for diagnostics in each compiled transformer.
    let source = include_str!("../upstream/collection.sus");
    let origin = crate::portable::SourceOrigin::new(source, None);
    let forms = read_forms(source).map_err(|error| SessionError::Compile(Diagnostic {
        span: error.span,
        message: error.message,
    }))?;
    for form in forms {
        let span = form.span.clone();
        macros.define_form_with_origin(form, span, Some(&origin))?;
    }
    Ok(())
}
