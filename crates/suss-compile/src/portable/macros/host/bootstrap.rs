//! Install the ordinary compiled macros shared by sessions and AOT.
use super::*;

pub(super) const NAMES: [&str; 15] = [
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
    Ok(())
}
