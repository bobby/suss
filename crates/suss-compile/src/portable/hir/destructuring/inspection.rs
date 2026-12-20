//! Outer expansions for compiler-recognized control forms. The normal analyzer
//! lowers these directly. Inspection constructs syntax without analyzing operands.
use super::*;
use crate::portable::resolve::ControlForm;

impl Analyzer<'_> {
    pub(in crate::portable::hir) fn inspect_bootstrap(
        &mut self,
        form: &Form,
        name: &Symbol,
        args: &[Form],
    ) -> Result<Option<Form>, Diagnostic> {
        use ControlForm::*;
        let resolved = self.environment.resolve_bootstrap_macro(self.phase, name);
        if matches!(resolved, Some(ResolvedBinding::BootstrapFn(_))) {
            let mut methods = self.destructured_function_arguments(form, args)?;
            let offset = usize::from(matches!(
                methods.first().map(|f| &f.kind),
                Some(Kind::Symbol(_))
            ));
            if matches!(methods.get(offset).map(|f| &f.kind), Some(Kind::Vector(_))) {
                let single = methods.split_off(offset);
                methods.push(make(form, Kind::List(single)));
            }
            return Ok(Some(call(form, "fn*", methods)));
        }
        let Some(ResolvedBinding::BootstrapControl { operation, .. }) = resolved else {
            return Ok(None);
        };
        let nil = || make(form, Kind::Nil);
        let invalid = || fail(form.span.clone(), format!("Invalid {} form", name.name));
        let binding = |key: Form, value: Form, body: Form| {
            let pair = make(form, Kind::Vector(vec![key, value]));
            call(form, "clojure.core/let", vec![pair, body])
        };
        let mut fresh = |stem| {
            let mut expansion = self.control_expansion(form);
            let local = expansion.fresh(form, stem);
            self.next = expansion.next;
            local
        };
        Ok(Some(match operation {
            ThreadFirst => Self::thread_first(form, args)?,
            When | WhenNot => {
                let (test, body) = args.split_first().ok_or_else(invalid)?;
                let mut arms = vec![test.clone()];
                if operation == WhenNot {
                    arms.push(nil());
                }
                arms.push(call(form, "do", body.to_vec()));
                call(form, "if", arms)
            }
            IfNot | IfLet if args.len() == 2 => {
                let op = if operation == IfNot {
                    "clojure.core/if-not"
                } else {
                    "clojure.core/if-let"
                };
                call(form, op, vec![args[0].clone(), args[1].clone(), nil()])
            }
            IfNot => {
                let [test, yes, no] = args else {
                    return Err(invalid());
                };
                let negate = call(form, "clojure.core/not", vec![test.clone()]);
                call(form, "if", vec![negate, yes.clone(), no.clone()])
            }
            IfLet => {
                let [
                    Form {
                        kind: Kind::Vector(pair),
                        ..
                    },
                    yes,
                    no,
                ] = args
                else {
                    return Err(invalid());
                };
                let [pattern, test] = pair.as_slice() else {
                    return Err(invalid());
                };
                let temp = fresh("test");
                let yes = binding(pattern.clone(), temp.clone(), yes.clone());
                let body = call(form, "if", vec![temp.clone(), yes, no.clone()]);
                binding(temp, test.clone(), body)
            }
            And | Or => match args {
                [] if operation == And => make(form, Kind::Bool(true)),
                [] => nil(),
                [only] => only.clone(),
                [first, rest @ ..] => {
                    let temp = fresh("test");
                    let op = if operation == And {
                        "clojure.core/and"
                    } else {
                        "clojure.core/or"
                    };
                    let tail = call(form, op, rest.to_vec());
                    let mut arms = vec![temp.clone(), tail, temp.clone()];
                    if operation == Or {
                        arms.swap(1, 2);
                    }
                    binding(temp, first.clone(), call(form, "if", arms))
                }
            },
            Cond => match args {
                [] => nil(),
                [test, then, rest @ ..] => {
                    let otherwise = call(form, "clojure.core/cond", rest.to_vec());
                    call(form, "if", vec![test.clone(), then.clone(), otherwise])
                }
                _ => return Err(invalid()),
            },
            AsThread => {
                let [value, key, steps @ ..] = args else {
                    return Err(invalid());
                };
                let (last, initial) = steps.split_last().unwrap_or((key, &[]));
                let mut bindings = vec![key.clone(), value.clone()];
                for step in initial {
                    bindings.extend([key.clone(), step.clone()]);
                }
                call(
                    form,
                    "clojure.core/let",
                    vec![make(form, Kind::Vector(bindings)), last.clone()],
                )
            }
            Declare => call(
                form,
                "do",
                args.iter()
                    .map(|arg| call(form, "def", vec![arg.clone()]))
                    .collect(),
            ),
            _ => return Ok(None),
        }))
    }
}

impl Analyzer<'_> {
    /// Expansion inspection exposes the public core namespace. Leave names
    /// supplied by callers alone, including explicit implementation qualifiers.
    pub(in crate::portable::hir) fn public_expansion_symbols(
        &mut self,
        input: &Form,
        output: &mut Form,
    ) -> Result<(), Diagnostic> {
        let internal =
            |s: &Symbol| matches!(s.namespace.as_deref(), Some("suss.core" | "cljs.core"));
        let mut supplied = std::collections::HashSet::new();
        let mut forms = vec![input];
        while let Some(form) = forms.pop() {
            self.expander.charge_expansion_work(1, form.span.clone())?;
            match &form.kind {
                Kind::Symbol(s) if internal(s) => {
                    supplied.insert(s);
                }
                Kind::List(xs) | Kind::Vector(xs) | Kind::Map(xs) | Kind::Set(xs) => {
                    forms.extend(xs)
                }
                _ => {}
            }
        }
        let mut forms = vec![output];
        while let Some(form) = forms.pop() {
            self.expander.charge_expansion_work(1, form.span.clone())?;
            match &mut form.kind {
                Kind::Symbol(s) if internal(s) && !supplied.contains(&*s) => {
                    s.namespace = Some("clojure.core".into());
                }
                Kind::List(xs) | Kind::Vector(xs) | Kind::Map(xs) | Kind::Set(xs) => {
                    forms.extend(xs)
                }
                _ => {}
            }
        }
        Ok(())
    }
}
