// Copyright (c) Rich Hickey. All rights reserved.
// The use and distribution terms for this software are covered by the
// Eclipse Public License 1.0 (http://opensource.org/licenses/eclipse-1.0.php)
// which can be found in the file epl-v10.html at the root of this distribution.
// By using this software in any fashion, you are agreeing to be bound by
// the terms of this license.
// You must not remove this notice, or any other, from this software.
// SPDX-License-Identifier: EPL-1.0
// The loop expansion follows cljs/core.cljc 791–813 at
// c4295f303100bbf5afac449242d30bca1126f1a1.
use super::*;

impl Analyzer<'_> {
    pub(super) fn control_expansion(&self, form: &Form) -> Expansion {
        let mut occupied = self
            .locals
            .keys()
            .chain(self.fields.keys())
            .cloned()
            .collect();
        collect_names(form, &mut occupied);
        Expansion {
            next: self.next,
            occupied,
            context: "let",
        }
    }

    pub(in crate::portable::hir) fn destructured_if_let(
        &mut self,
        form: &Form,
        pair: &[Form],
        branches: &[Form],
    ) -> Result<Form, Diagnostic> {
        let mut expansion = self.control_expansion(form);
        let test = expansion.fresh(form, "test");
        let mut success = Vec::new();
        expansion.bind(&mut success, &pair[0], test.clone())?;
        self.next = expansion.next;
        let consequent = call(
            form,
            "let*",
            vec![make(form, Kind::Vector(success)), branches[0].clone()],
        );
        let mut arms = vec![test.clone(), consequent];
        arms.extend_from_slice(&branches[1..]);
        let outer = make(form, Kind::Vector(vec![test, pair[1].clone()]));
        Ok(call(form, "let*", vec![outer, call(form, "if", arms)]))
    }

    pub(in crate::portable::hir) fn destructured_loop(
        &mut self,
        form: &Form,
    ) -> Result<Option<Form>, Diagnostic> {
        let Kind::List(parts) = &form.kind else {
            unreachable!()
        };
        let Some(Form {
            kind: Kind::Vector(entries),
            ..
        }) = parts.get(1)
        else {
            return Ok(None);
        };
        if entries.len() % 2 != 0
            || !entries
                .iter()
                .step_by(2)
                .any(|k| matches!(k.kind, Kind::Vector(_) | Kind::Map(_)))
        {
            return Ok(None);
        }
        let mut expansion = self.control_expansion(form);
        let mut initial = Vec::new();
        let mut raw = Vec::new();
        let mut iteration = Vec::new();
        // Initial values can refer to preceding patterns. The recurrence
        // target still accepts exactly one raw value per source pair.
        for pair in entries.chunks_exact(2) {
            let name = if matches!(pair[0].kind, Kind::Symbol(_)) {
                initial.extend_from_slice(pair);
                pair[0].clone()
            } else {
                let name = expansion.fresh(&pair[0], "loop");
                initial.extend([name.clone(), pair[1].clone()]);
                expansion.bind(&mut initial, &pair[0], name.clone())?;
                expansion.bind(&mut iteration, &pair[0], name.clone())?;
                name
            };
            raw.extend([name.clone(), name]);
        }
        self.next = expansion.next;
        let mut body = vec![make(form, Kind::Vector(iteration))];
        body.extend_from_slice(&parts[2..]);
        let inner = call(
            form,
            "loop*",
            vec![make(form, Kind::Vector(raw)), call(form, "let*", body)],
        );
        Ok(Some(call(
            form,
            "let*",
            vec![make(form, Kind::Vector(initial)), inner],
        )))
    }
}
