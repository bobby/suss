//! Evaluate the receiver once before the property lookup and arguments.
use super::*;

impl Analyzer<'_> {
    pub(super) fn named_method(
        &mut self,
        form: &Form,
        name: &str,
        args: &[Form],
    ) -> Result<Hir, Diagnostic> {
        let Some(owner) = args.first() else {
            return Err(fail(form.span.clone(), "Method call requires a receiver"));
        };
        let key = Self::object_method_name(form, name)?;
        let value = self.form(owner)?;
        let receiver = self.fresh_binding(owner, value);
        let read = self.local(owner, receiver.id);
        let key = self.literal_form(form, Literal::String(key.encode_utf16().collect()));
        let lookup = self.callable_named_get(form, read.clone(), key, name)?;
        let method = self.fresh_binding(form, lookup);
        let mut arguments = vec![self.local(form, method.id), read.clone()];
        for arg in &args[1..] {
            arguments.push(self.form(arg)?);
        }
        let invoke = self.nominal(form, Nominal::ObjectInvoke, arguments);
        let expr = |kind| Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(kind),
        };
        // Check the actual value, even for an inferred string. A once closure
        // may have cleared the capture. Nil must take the ordinary catchable
        // method-error path, and user types can supply their own methods.
        let helper = match (name, args.len()) {
            ("toUpperCase", 1) => Some("string-upper-case"),
            ("length", 1) => Some("string-length"),
            _ => None,
        };
        let mut bindings = vec![receiver];
        let body = if let Some(helper) = helper
            && let Ok(call) = self.core_helper_call(form, helper, vec![read.clone()])
        {
            expr(Expression::If {
                condition: Box::new(self.nominal(form, Nominal::IsString, vec![read])),
                consequent: Box::new(call),
                alternative: Box::new(expr(Expression::Let {
                    bindings: vec![method],
                    body: Box::new(invoke),
                })),
            })
        } else {
            bindings.push(method);
            invoke
        };
        Ok(expr(Expression::Let {
            bindings,
            body: Box::new(body),
        }))
    }
}
