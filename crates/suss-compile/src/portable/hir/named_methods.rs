//! Evaluate the receiver once before the property lookup and arguments.
use super::*;
use crate::portable::resolve::advice;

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
        // A user's call names a missing method in its error. The arguments are
        // evaluated first, as for a call that succeeds.
        let mut operands = Vec::new();
        let absent = if self.privileged { None } else {
            let member = self.literal_form(form, Literal::String(format!(".{name}").encode_utf16().collect()));
            self.core_helper_call(form, "missing-member", vec![member, read.clone()]).ok()
        };
        if absent.is_some() {
            for argument in &mut arguments[2..] {
                let ty = argument.ty;
                let binding = self.fresh_binding(form, argument.clone());
                *argument = self.local(form, binding.id);
                argument.ty = ty;
                operands.push(binding);
            }
        }
        let mut invoke = self.nominal(form, Nominal::ObjectInvoke, arguments);
        let expr = |kind| Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(kind),
        };
        if let Some(absent) = absent {
            let mut test = expr(Expression::NilTest(Box::new(self.local(form, method.id))));
            test.ty = Type::Bool;
            invoke = expr(Expression::Let {
                bindings: operands,
                body: Box::new(expr(Expression::If {
                    condition: Box::new(test),
                    consequent: Box::new(absent),
                    alternative: Box::new(invoke),
                })),
            });
        }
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
        } else if let Some(check) = self.check_jvm_method(form, name, read) {
            let call = expr(Expression::Let { bindings: vec![method], body: Box::new(invoke) });
            self.do_hir(form, vec![check, call])
        } else {
            bindings.push(method);
            invoke
        };
        Ok(expr(Expression::Let {
            bindings,
            body: Box::new(body),
        }))
    }

    /// Throw if a value lacks a common method of a JVM class that a function
    /// replaces. Look up nothing first: some lookups throw a vaguer error.
    fn check_jvm_method(&mut self, form: &Form, name: &str, value: Hir) -> Option<Hir> {
        let (receiver, instead) = advice::method(name).filter(|_| !self.privileged)?;
        let arguments = [format!(".{name}"), receiver.into(), instead.into()]
            .map(|text| self.literal_form(form, Literal::String(text.encode_utf16().collect())));
        let [member, receiver, instead] = arguments;
        self.core_helper_call(form, "check-jvm-method", vec![value, member, receiver, instead]).ok()
    }
}
