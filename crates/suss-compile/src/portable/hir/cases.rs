//! Scalar and keyword bootstrap for pinned core.cljc case (2405–2474).
//! Used before the compiled Clojure case macro is loaded; ordinary source
//! compilation with CompiledMacros uses its literal hash dispatch instead.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone)]
enum CaseConstant {
    Scalar(Literal),
    Keyword(String),
}
fn constant(form: &Form) -> Result<(CaseConstant, (u8, Vec<u8>)), Diagnostic> {
    Ok(match &form.kind {
        Kind::Nil => (CaseConstant::Scalar(Literal::Nil), (0, vec![])),
        Kind::Bool(value) => (
            CaseConstant::Scalar(Literal::Bool(*value)),
            (1, vec![u8::from(*value)]),
        ),
        Kind::Number(value) => {
            let bits = if *value == 0.0 {
                0
            } else if value.is_nan() {
                f64::NAN.to_bits()
            } else {
                value.to_bits()
            };
            (
                CaseConstant::Scalar(Literal::Number(*value)),
                (2, bits.to_be_bytes().to_vec()),
            )
        }
        // Longs and doubles are different case constants, as in Clojure.
        Kind::Long(value) => (
            CaseConstant::Scalar(Literal::Long(*value)),
            (17, value.to_be_bytes().to_vec()),
        ),
        Kind::String(units) => (
            CaseConstant::Scalar(Literal::String(units.clone())),
            (
                3,
                units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
            ),
        ),
        Kind::Keyword(value) => {
            let fqn = value.namespace.as_ref().map_or_else(
                || value.name.clone(),
                |namespace| format!("{namespace}/{}", value.name),
            );
            (CaseConstant::Keyword(fqn.clone()), (4, fqn.into_bytes()))
        }
        Kind::Exact(number) => match &number.value {
            suss_reader::forms::ExactValue::Integer { value, big } => {
                let key = match num_traits::ToPrimitive::to_i64(value) {
                    Some(long) => (17, long.to_be_bytes().to_vec()),
                    None => (18, value.to_string().into_bytes()),
                };
                (CaseConstant::Scalar(Literal::BigInt { negative: num_traits::Signed::is_negative(value),
                    limbs: value.to_u32_digits().1, big_integer: !big }), key)
            }
            suss_reader::forms::ExactValue::Ratio { numerator, denominator } => (
                CaseConstant::Scalar(Literal::Ratio { negative: num_traits::Signed::is_negative(numerator),
                    numerator: numerator.to_u32_digits().1, denominator: denominator.to_u32_digits().1 }),
                (19, number.canonical().into_bytes()),
            ),
            suss_reader::forms::ExactValue::Decimal { unscaled, scale } => (
                CaseConstant::Scalar(Literal::Decimal { negative: num_traits::Signed::is_negative(unscaled),
                    unscaled: unscaled.to_u32_digits().1, scale: *scale }),
                (20, format!("{unscaled}:{scale}").into_bytes()),
            ),
        },
        _ => {
            return Err(fail(
                form.span.clone(),
                "case bootstrap requires scalar literal constants",
            ));
        }
    })
}

impl Analyzer<'_> {
    pub(super) fn case_form(
        &mut self,
        form: &Form,
        args: &[Form],
        context: super::super::AnalysisContext,
        tail: bool,
    ) -> Result<Hir, Diagnostic> {
        if args.is_empty() {
            return Err(fail(form.span.clone(), "case requires a selector"));
        }
        let explicit_default = args.len() % 2 == 0;
        let mut seen = BTreeSet::new();
        let mut groups = vec![];
        for pair in args[1..].chunks_exact(2) {
            let constants = match &pair[0].kind {
                Kind::List(constants) => constants.as_slice(),
                _ => std::slice::from_ref(&pair[0]),
            };
            if constants.is_empty() {
                return Err(fail(
                    pair[0].span.clone(),
                    "case bootstrap requires nonempty groups",
                ));
            }
            let mut group = vec![];
            for syntax in constants {
                let (value, key) = constant(syntax)?;
                if !seen.insert(key) {
                    return Err(fail(syntax.span.clone(), "Duplicate case test constant"));
                }
                self.expander.charge_expansion_work(1, syntax.span.clone())?;
                group.push((syntax, value));
            }
            groups.push((group, &pair[1]));
        }
        let keywords = !groups.is_empty() && groups.iter().all(|(group, _)| {
            group.iter().all(|(_, value)| matches!(value, CaseConstant::Keyword(_)))
        });
        // Analyze user expressions in source order, then build branching from
        // the already analyzed arms. Selector effects happen exactly once even
        // with no clauses.
        let value = self.form(&args[0])?;
        let binding = self.fresh_binding(&args[0], value);
        let mut selected = self.local(&args[0], binding.id);
        let mut bindings = vec![binding];
        if keywords {
            // Pinned case uses the live qualified keyword? predicate and reads
            // fqn only in its true branch. Non-keyword selectors become nil.
            let predicate = Form {
                span: args[0].span.clone(),
                metadata: vec![],
                kind: Kind::Symbol(suss_reader::Symbol::namespaced("suss.core", "keyword?")),
            };
            let callee = self.form(&predicate)?;
            let condition = Hir {
                source: None,
                span: form.span.clone(),
                metadata: vec![],
                ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Call {
                    callee: Box::new(callee),
                    arguments: vec![selected.clone()],
                }),
            };
            let key = self.literal_form(form, Literal::String("fqn".encode_utf16().collect()));
            // The pinned case lowering projects a keyword's private fqn field.
            // Even if keyword? is redefined, this read cannot reach other built-in
            // storage: only Keyword has an fqn field, and a user object yields its own.
            let name = self.nominal(form, Nominal::CoreNamedGet, vec![selected, key]);
            let fallback = self.literal_form(form, Literal::Nil);
            let projected = self.control_if(form, condition, name, fallback);
            let binding = self.fresh_binding(&args[0], projected);
            selected = self.local(&args[0], binding.id);
            bindings.push(binding);
        }
        // The pinned case macro binds its selector in a let before branching.
        let context = context.returning();
        let mut arms = vec![];
        for (group, body) in groups {
            arms.push((group, self.form_in(body, context, tail)?));
        }
        let mut body = if explicit_default {
            self.form_in(args.last().unwrap(), context, tail)?
        } else {
            // Only a miss formats the original selector. Bare bootstrap
            // fragments may not have the shipped core string printer.
            let original = self.local(&args[0], bindings[0].id);
            let prefix = self.literal_form(form, Literal::String("No matching clause: ".encode_utf16().collect()));
            let message = self.core_helper_call(form, "str", vec![prefix, original])
                .unwrap_or_else(|_| self.literal_form(form, Literal::String("No matching clause".encode_utf16().collect())));
            let error = self.nominal(form, Nominal::LanguageError, vec![message]);
            Hir { source: None, metadata: vec![], span: form.span.clone(), ty: Type::Value,
                kind: std::sync::Arc::new(Expression::Throw(Box::new(error))) }
        };
        for (group, result) in arms.into_iter().rev() {
            let mut condition = self.literal_form(form, Literal::Bool(false));
            for (syntax, value) in group.into_iter().rev() {
                // Scalar dispatch never consults the public equality Var.
                // Only all-keyword tables project the selector to its fqn.
                let constant = match value {
                    CaseConstant::Scalar(value) => self.literal_form(syntax, value),
                    CaseConstant::Keyword(name) if keywords => {
                        self.literal_form(syntax, Literal::String(name.encode_utf16().collect()))
                    }
                    CaseConstant::Keyword(_) => self.form(syntax)?,
                };
                let comparison = Hir {
                    source: None,
                    span: syntax.span.clone(),
                    metadata: syntax.metadata.clone(),
                    ty: Type::Bool,
                    kind: std::sync::Arc::new(Expression::Comparison {
                        operation: Comparison::CaseEqual,
                        arguments: vec![selected.clone(), constant],
                    }),
                };
                condition = self.control_if(
                    form,
                    comparison,
                    self.literal_form(form, Literal::Bool(true)),
                    condition,
                );
            }
            body = self.control_if(form, condition, result, body);
        }
        Ok(Hir {
            source: None,
            span: form.span.clone(),
            metadata: form.metadata.clone(),
            ty: body.ty,
            kind: std::sync::Arc::new(Expression::Let {
                bindings,
                body: Box::new(body),
            }),
        })
    }
}
