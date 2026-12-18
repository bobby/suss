//! Install the ordinary compiled macros shared by sessions and AOT.
use super::*;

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
    // Shipped record macro implementations build forms from core's Cons
    // directly, so they are evaluated as core (#279).
    macros
        .session
        .eval_privileged(crate::portable_record_factories::SOURCE)?;
    macros
        .session
        .eval_privileged(crate::portable_record_label::SOURCE)?;
    macros
        .session
        .eval_privileged(crate::portable_record_protocol_facts::SOURCE)?;
    macros
        .session
        .eval_privileged(crate::portable_record_emitter::SOURCE)?;
    macros
        .session
        .eval_privileged(crate::portable_record_public::SOURCE)?;
    macros.enter_namespace("suss.core")?;
    macros.define(crate::portable_record_public::MACRO_SOURCE)?;
    macros.enter_namespace("user")?;
    Ok(())
}
