use suss_cli::{portable_macro_data::FormBridge, portable_session::Session};
use suss_compile::portable::{self, Diagnostic, ExpansionContext, ExpansionHost, SourceOrigin};
use suss_reader::forms::{Form, Kind};

#[derive(Default)]
struct Positions {
    calls: Vec<(usize, usize)>,
}
impl ExpansionHost for Positions {
    fn expand(
        &mut self,
        form: &Form,
        context: ExpansionContext<'_>,
    ) -> Result<Option<Form>, Diagnostic> {
        let Kind::List(items) = &form.kind else {
            return Ok(None);
        };
        let Kind::Symbol(operator) = &items[0].kind else {
            return Ok(None);
        };
        if operator.namespace.is_some()
            || !matches!(operator.name.as_str(), "position" | "inspect-local")
        {
            return Ok(None);
        }
        let location = if operator.name == "inspect-local" {
            let Some(Form {
                kind: Kind::Symbol(name),
                ..
            }) = items.get(1)
            else {
                panic!("local name")
            };
            let binding = context
                .locals
                .get(&name.name)
                .expect("actual lexical declaration");
            binding
                .origin
                .as_ref()
                .and_then(|origin| origin.symbol_position(&binding.declaration))
        } else {
            context
                .origin
                .and_then(|origin| origin.position(form.span.start))
        }
        .ok_or_else(|| Diagnostic {
            span: form.span.clone(),
            message: "Position requires an actual source origin".into(),
        })?;
        self.calls.push((location.line, location.column));
        Ok(Some(Form {
            span: form.span.clone(),
            metadata: vec![],
            kind: Kind::Vector(
                [location.line, location.column]
                    .into_iter()
                    .map(|n| Form {
                        span: form.span.clone(),
                        metadata: vec![],
                        kind: Kind::Number(n as f64),
                    })
                    .collect(),
            ),
        }))
    }
}

#[test]
fn compiler_macro_unknown_origin_is_not_reused_or_fabricated_and_invalid_offsets_are_rejected() {
    let source = "(position)";
    let forms = suss_reader::forms::read_forms(source).unwrap();
    let mut host = Positions::default();
    let error = portable::prepare_fragment_forms_with_expander(
        forms,
        0..source.len(),
        &portable::resolve::Environment::default(),
        portable::resolve::Phase::Runtime,
        &mut host,
    )
    .err()
    .expect("no fabricated source location");
    assert_eq!(error.span, 0..source.len());
    assert!(error.message.contains("actual source origin"));
    let origin = SourceOrigin::new("𝄞\r\nλ\r", None);
    assert!(origin.position(1).is_none());
    assert!(origin.position(usize::MAX).is_none());
    assert_eq!(origin.position(4).unwrap().column, 3);
    assert_eq!(origin.position(6).unwrap().line, 2);
    assert_eq!(origin.position(origin.text().len()).unwrap().line, 3);
}
