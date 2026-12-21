//! Check the lexical parking boundary before lowering both forms to the
//! same scheduler. A nested ordinary future shadows the surrounding go.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Suspension {
    Future,
    Go,
}

impl Analyzer<'_> {
    pub(super) fn async_form(
        &mut self,
        form: &Form,
        name: &str,
        args: &[Form],
    ) -> Result<Hir, Diagnostic> {
        if matches!(name, "future*" | "go*") {
            let outer = self.suspension.replace(if name == "go*" {
                Suspension::Go
            } else {
                Suspension::Future
            });
            let target = self.target.take();
            let locals = self.locals.clone();
            let body = self.analyzed_body(
                args,
                form.span.clone(),
                super::super::AnalysisContext::Return,
                false,
            );
            self.suspension = outer;
            self.target = target;
            self.locals = locals;
            let body = body?;
            let mut captures = BTreeSet::new();
            free_bindings(&body, &BTreeSet::new(), &mut captures);
            *self.source_nodes.last_mut().expect("source node fact slot") = Some(
                std::sync::Arc::new(SourceNode::Future(std::sync::Arc::new(body.clone()))),
            );
            return Ok(Hir {
                source: None,
                span: form.span.clone(),
                metadata: form.metadata.clone(),
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Future {
                    captures: captures.into_iter().collect(),
                    body: Box::new(body),
                }),
            });
        }
        if name == "park*" && self.suspension != Some(Suspension::Go) {
            return Err(fail(
                form.span.clone(),
                "channel parking requires a go body",
            ));
        }
        if self.suspension.is_none() {
            return Err(fail(
                form.span.clone(),
                "await is legal only inside a future body",
            ));
        }
        if args.len() != 1 {
            return Err(fail(
                form.span.clone(),
                "await requires exactly one operand",
            ));
        }
        let value = self.form(&args[0])?;
        *self.source_nodes.last_mut().expect("source node fact slot") = Some(std::sync::Arc::new(
            SourceNode::Await(std::sync::Arc::new(value.clone())),
        ));
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: Type::Value,
            kind: std::sync::Arc::new(Expression::Await {
                value: Box::new(value),
            }),
        })
    }
}
