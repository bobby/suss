// Copyright (c) Rich Hickey. All rights reserved.
// The use and distribution terms for this software are covered by the
// Eclipse Public License 1.0 (http://opensource.org/licenses/eclipse-1.0.php)
// which can be found in the file epl-v10.html at the root of this distribution.
// By using this software in any fashion, you are agreeing to be bound by
// the terms of this license.
// You must not remove this notice, or any other, from this software.
// SPDX-License-Identifier: EPL-1.0
// Checked binding expansion adapted from destmap* and selector-impl in
// clojure/core.clj, org.clojure/clojure 1.13.0-alpha12. Suss core handles
// lookups, absent keys and constructing the projections at run time.
use super::*;

const OUTPUTS: [&str; 4] = ["select", "excess", "missing", "all"];

fn directive<'a>(items: &'a [Form], name: &str) -> Option<&'a Form> {
    items
        .chunks_exact(2)
        .find(|pair| keyword(&pair[0], name))
        .map(|pair| &pair[1])
}
fn key(parent: &Form, name: &str) -> Form {
    make(parent, Kind::Keyword(Keyword::new(name)))
}
fn pairs(form: &Form) -> Result<&[Form], Diagnostic> {
    if let Kind::Map(items) = &form.kind {
        Ok(items)
    } else {
        Err(fail(form.span.clone(), "expected a map"))
    }
}
pub(super) fn checked(items: &[Form]) -> bool {
    items.chunks_exact(2).any(|entry| {
        matches!(&entry[0].kind, Kind::Keyword(k) if OUTPUTS.contains(&k.name.as_str())
            || matches!(k.name.as_str(), "defaults" | "req!" | "keys!" | "syms!" | "strs!"))
            || (keyword(&entry[0], "or")
                && matches!(&entry[1].kind, Kind::Map(kvs)
            if kvs.iter().step_by(2).any(|k| matches!(k.kind, Kind::Keyword(_) | Kind::String(_)))))
            || matches!(&entry[1].kind, Kind::Vector(v) if v.iter().any(ampersand))
    })
}

struct Field {
    target: Option<Form>,
    lookup: Form,
    required: bool,
}

fn fields(items: &[Form], invalid: &impl Fn() -> Diagnostic) -> Result<Vec<Field>, Diagnostic> {
    let mut fields = Vec::new();
    for entry in items.chunks_exact(2) {
        let (binding, value) = (&entry[0], &entry[1]);
        let Kind::Keyword(dir) = &binding.kind else {
            fields.push(Field {
                target: Some(binding.clone()),
                lookup: value.clone(),
                required: false,
            });
            continue;
        };
        if OUTPUTS.contains(&dir.name.as_str()) || matches!(dir.name.as_str(), "as" | "or") {
            if dir.namespace.is_some()
                || (dir.name != "or"
                    && !matches!(&value.kind, Kind::Symbol(sym) if sym.namespace.is_none()))
            {
                return Err(invalid());
            }
            continue;
        }
        if keyword(binding, "req!") {
            for pair in pairs(value)?.chunks_exact(2).rev() {
                if !matches!(&pair[0].kind, Kind::Symbol(sym) if sym.namespace.is_none())
                    && !matches!(&pair[0].kind, Kind::Map(_))
                {
                    return Err(invalid());
                }
                fields.push(Field {
                    target: Some(pair[0].clone()),
                    lookup: pair[1].clone(),
                    required: true,
                });
            }
            continue;
        }
        let base = dir.name.strip_suffix('!').unwrap_or(&dir.name);
        if !matches!(base, "keys" | "syms" | "strs") || (base == "strs" && dir.namespace.is_some())
        {
            return Err(invalid());
        }
        let required = dir.name.ends_with('!');
        let Kind::Vector(names) = &value.kind else {
            return Err(invalid());
        };
        let mut bound = true;
        for name in names {
            if ampersand(name) {
                if !bound {
                    return Err(fail(
                        name.span.clone(),
                        "& can only appear once in a binding directive",
                    ));
                }
                bound = false;
                continue;
            }
            let lookup = if bound {
                let (ns, local) = match &name.kind {
                    Kind::Symbol(sym) => (&sym.namespace, &sym.name),
                    Kind::Keyword(kw) if base == "keys" => (&kw.namespace, &kw.name),
                    _ => return Err(invalid()),
                };
                if ns.is_some() && (dir.namespace.is_some() || base == "strs") {
                    return Err(invalid());
                }
                let namespace = ns.clone().or_else(|| dir.namespace.clone());
                match base {
                    "keys" => make(
                        name,
                        Kind::Keyword(Keyword {
                            namespace,
                            name: local.clone(),
                        }),
                    ),
                    "syms" => call(
                        name,
                        "quote",
                        vec![make(
                            name,
                            Kind::Symbol(Symbol {
                                namespace,
                                name: local.clone(),
                            }),
                        )],
                    ),
                    "strs" => make(name, Kind::String(local.encode_utf16().collect())),
                    _ => return Err(invalid()),
                }
            } else {
                match &name.kind {
                    Kind::Symbol(sym) => {
                        return Err(fail(
                            name.span.clone(),
                            format!(
                                "'{sym}' - binding symbols can only appear before '&', use keys after"
                            ),
                        ));
                    }
                    Kind::Keyword(kw) if base == "keys" && kw.namespace.is_none() => make(
                        name,
                        Kind::Keyword(Keyword {
                            namespace: dir.namespace.clone(),
                            name: kw.name.clone(),
                        }),
                    ),
                    _ => name.clone(),
                }
            };
            fields.push(Field {
                target: bound.then(|| name.clone()),
                lookup,
                required,
            });
        }
    }
    Ok(fields)
}

impl Expansion {
    pub(super) fn checked_map(
        &mut self,
        out: &mut Vec<Form>,
        pattern: &Form,
        items: &[Form],
        value: Form,
    ) -> Result<(), Diagnostic> {
        let fields = fields(items, &|| self.invalid_pattern(pattern))?;
        let nil = make(pattern, Kind::Nil);
        let mut defaults = Vec::new();
        if let Some(values) = directive(items, "or") {
            for pair in pairs(values)?.chunks_exact(2) {
                let name = self.fresh(pattern, "default");
                out.extend([name.clone(), pair[1].clone()]);
                defaults.push((&pair[0], name, false));
            }
        }
        let map = self.fresh(pattern, "map");
        out.extend([
            map.clone(),
            call(pattern, "clojure.core/--destructure-map", vec![value]),
        ]);
        if let Some(alias) = directive(items, "as") {
            out.extend([alias.clone(), map.clone()]);
        }
        let missing = directive(items, "missing");
        let sentinel = self.fresh(pattern, "notfound");
        if let Some(m) = missing {
            out.extend([
                m.clone(),
                nil.clone(),
                sentinel.clone(),
                call(
                    pattern,
                    "fn*",
                    vec![make(pattern, Kind::Vector(vec![])), nil.clone()],
                ),
            ]);
        }
        let mut nested = std::collections::BTreeMap::<&str, Vec<Form>>::new();
        let mut selected = Vec::new();
        let mut default_map = Vec::new();
        for Field {
            target,
            lookup,
            required,
        } in fields
        {
            // Reuse the key value in every projection, even for an effectful
            // expression in a renamed binding.
            let k = self.fresh(&lookup, "key");
            out.extend([k.clone(), lookup.clone()]);
            selected.push(k.clone());
            let local = target.as_ref().and_then(Self::local);
            let mut args = vec![map.clone(), k.clone()];
            for (key, name, used) in &mut defaults {
                if local.as_ref().is_some_and(|l| equal(key, l)) || equal(key, &lookup) {
                    if required {
                        let spelling = match &lookup.kind {
                            Kind::Keyword(kw) => kw.to_string(),
                            Kind::String(text) => String::from_utf16_lossy(text),
                            Kind::List(items) if items.len() == 2 => match &items[1].kind {
                                Kind::Symbol(sym) => format!("(quote {sym})"),
                                _ => String::from("binding"),
                            },
                            _ => String::from("binding"),
                        };
                        return Err(fail(
                            lookup.span.clone(),
                            format!("Can't supply default value for required key: {spelling}"),
                        ));
                    }
                    if args.len() != 2 {
                        return Err(fail(
                            lookup.span.clone(),
                            "Multiple defaults for the same key",
                        ));
                    }
                    *used = true;
                    default_map.extend([k.clone(), name.clone()]);
                    args.push(name.clone());
                }
            }
            // Keys after & contribute their defaults to projections even
            // when no local needs to read the selected value.
            if target.is_none() && !required {
                continue;
            }
            let mut target = target.unwrap_or_else(|| self.fresh(pattern, "unused"));
            let v = if required && missing.is_none() {
                call(pattern, "clojure.core/--binding-req!", args)
            } else if let Some(m) = missing.filter(|_| required) {
                let value = self.fresh(pattern, "value");
                let absent = self.fresh(pattern, "absent");
                args.push(sentinel.clone());
                out.extend([
                    value.clone(),
                    call(pattern, "clojure.core/--binding-get", args),
                    absent.clone(),
                    call(
                        pattern,
                        "clojure.core/identical?",
                        vec![value.clone(), sentinel.clone()],
                    ),
                    m.clone(),
                    call(
                        pattern,
                        "if",
                        vec![
                            absent.clone(),
                            call(
                                pattern,
                                "clojure.core/assoc",
                                vec![m.clone(), k.clone(), nil.clone()],
                            ),
                            m.clone(),
                        ],
                    ),
                ]);
                call(pattern, "if", vec![absent, nil.clone(), value])
            } else {
                call(pattern, "clojure.core/--binding-get", args)
            };
            if let Kind::Map(sub) = &mut target.kind {
                for d in OUTPUTS {
                    if directive(items, d).is_some() {
                        let name = if let Some(name) = directive(sub, d) {
                            name.clone()
                        } else {
                            let name = self.fresh(pattern, d);
                            sub.extend([key(pattern, d), name.clone()]);
                            name
                        };
                        nested.entry(d).or_default().extend([k.clone(), name]);
                    }
                }
            }
            self.bind(out, &target, v)?;
        }
        if (directive(items, "select").is_some() || directive(items, "all").is_some())
            && defaults.iter().any(|(_, _, used)| !*used)
        {
            return Err(fail(
                pattern.span.clone(),
                "Default does not refer to a selected key",
            ));
        }
        let keys = make(pattern, Kind::Vector(selected));
        let defaults = if default_map.is_empty() {
            nil.clone()
        } else {
            make(pattern, Kind::Map(default_map))
        };
        for d in OUTPUTS {
            if let Some(name) = directive(items, d) {
                let mut args = match d {
                    "select" => vec![map.clone(), keys.clone(), defaults.clone()],
                    "excess" => vec![map.clone(), keys.clone()],
                    "missing" => vec![name.clone()],
                    _ => vec![map.clone(), defaults.clone()],
                };
                args.push(
                    nested
                        .remove(d)
                        .map(|v| make(pattern, Kind::Map(v)))
                        .unwrap_or_else(|| nil.clone()),
                );
                out.extend([
                    name.clone(),
                    call(pattern, &format!("clojure.core/--binding-{d}"), args),
                ]);
            }
        }
        Ok(())
    }
}

impl Analyzer<'_> {
    pub(in crate::portable::hir) fn selector_form(
        &mut self,
        form: &Form,
        args: &[Form],
    ) -> Result<Hir, Diagnostic> {
        let [pattern] = args else {
            return Err(fail(form.span.clone(), "selector requires one map"));
        };
        let mut items = pairs(pattern)?.to_vec();
        let mut expansion = self.control_expansion(form);
        let input = expansion.fresh(form, "input");
        let mut outputs = Vec::new();
        for d in OUTPUTS {
            if let Some(entry) = items.chunks_exact_mut(2).find(|entry| {
                keyword(&entry[0], d) && !matches!(entry[1].kind, Kind::Nil | Kind::Bool(false))
            }) {
                let name = expansion.fresh(pattern, d);
                entry[1] = name.clone();
                outputs.extend([key(pattern, d), name]);
            }
        }
        let result = match outputs.len() {
            0 => {
                return Err(fail(
                    pattern.span.clone(),
                    "form must contain at least one of :select :excess :missing :all",
                ));
            }
            2 => outputs.pop().unwrap(),
            _ => call(
                pattern,
                "clojure.core/some-vals",
                vec![make(pattern, Kind::Map(outputs))],
            ),
        };
        let mut bindings = Vec::new();
        expansion.checked_map(&mut bindings, pattern, &items, input.clone())?;
        self.next = expansion.next;
        let body = call(
            form,
            "let*",
            vec![make(form, Kind::Vector(bindings)), result],
        );
        self.form(&call(
            form,
            "fn*",
            vec![make(form, Kind::Vector(vec![input])), body],
        ))
    }
}
