//! Generate the private Suss constructors and projectors for the registry.
use super::{Registry, Shape, aot};
use wit_parser::TypeDefKind;

fn option(payload: usize, wrapped: bool) -> (String, String) {
    let (lift, project) = if wrapped {
        ("(suss.wit/present (get v 1))", "(suss.wit/value v)")
    } else {
        ("(get v 1)", "v")
    };
    (
        format!("(fn [v] (if (same (get v 0) 0) nil {lift}))"),
        format!("(fn [v] (if (same v nil) (arr 0 nil) (arr 1 (p{payload} {project}))))"),
    )
}

fn result(cases: &[(String, Option<usize>)], failure: &str) -> (String, String) {
    let mut lift = failure.to_owned();
    let mut project = failure.to_owned();
    for (i, (arm, child)) in cases.iter().enumerate().rev() {
        let constructor = format!("suss.result/{arm}");
        let (arg, has, value) = if let Some(child) = child {
            (
                "(get v 1)",
                "true",
                format!("(p{child} (suss.result/value v))"),
            )
        } else {
            ("", "false", "nil".to_owned())
        };
        lift = format!("(if (same (get v 0) {i}) ({constructor} {arg}) {lift})");
        project = format!(
            "(if ({constructor}? v) (if (same (suss.result/payload? v) {has}) (arr {i} {value}) {failure}) {project})"
        );
    }
    (format!("(fn [v] {lift})"), format!("(fn [v] {project})"))
}

fn tuple(fields: &[(Option<String>, u32, usize)], failure: &str) -> (String, String) {
    let values = fields
        .iter()
        .enumerate()
        .map(|(i, (_, _, child))| format!("(p{child} (get parts {i}))"))
        .collect::<Vec<_>>()
        .join(" ");
    (
        "(fn [v] (loop [i (alen v) out ()] (if (same i 0) out (let [j (suss.core/- i 1)] (recur j (conj out (get v j)))))))".into(),
        format!("(fn [v] (if (suss.core/list? v) (if (same (count v) {}) (let [parts (suss.core/to-array v)] (if (same (alen parts) {}) (arr {values}) {failure})) {failure}) {failure}))",fields.len(),fields.len()),
    )
}

impl Registry<'_> {
    /// Project the complete source value into private owned arrays before any
    /// canonical allocation. The Wasm validator then checks every leaf first.
    pub fn source(&self, records: aot::RecordNames<'_>) -> Result<String, aot::Diagnostic> {
        self.source_with(records, "")
    }
    pub(in crate::portable::aot) fn source_with(
        &self,
        records: aot::RecordNames<'_>,
        extra: &str,
    ) -> Result<String, aot::Diagnostic> {
        let mut source = format!(
            "(let [vs {} same suss.core/identical? eq suss.core/=\n arr suss.core/array get suss.core/aget put suss.core/aset\n alloc (fn [n] (suss.bootstrap/packed-array 6 n))\n keyword-class suss.core/Keyword map? suss.core/map? count suss.core/count has suss.core/contains? lookup suss.core/get assoc suss.core/assoc empty-map {{}} set? suss.core/set? conj suss.core/conj band suss.core/bit-and bor suss.core/bit-or alen suss.core/alength nth suss.core/nth seq suss.core/seq first suss.core/first next suss.core/next key suss.core/key val suss.core/val\n",
            aot::list_schema::SOURCE
        );
        for (id, node) in self.nodes.iter().enumerate() {
            let failure = format!(
                "(throw \"WIT {} requires its declared {} shape\")",
                node.name,
                if matches!(node.shape, Shape::Product { record: true, .. }) {
                    "record"
                } else {
                    "value"
                }
            );
            let kind = |index: usize| {
                self.nodes[index]
                    .declaration
                    .map(|id| &self.resolve.types[id].kind)
            };
            let (lift, project) = if let Some((flags, names)) = &node.symbols {
                source.push_str(&format!(
                    "symbols{id} (arr {})\n",
                    names
                        .iter()
                        .map(|name| format!(":{name}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
                if *flags {
                    let mut lift = "s0 #{} ".to_owned();
                    let mut bindings = String::new();
                    let mut counts = vec!["0".to_owned()];
                    let mut bits = vec!["0".to_owned()];
                    for i in 0..names.len() {
                        let mask = 1_u64 << i;
                        lift.push_str(&format!("s{} (if (eq (band v {mask}) 0) s{i} (conj s{i} (get symbols{id} {i}))) ", i + 1));
                        bindings.push_str(&format!("b{i} (has v (get symbols{id} {i})) "));
                        counts.push(format!("(if b{i} 1 0)"));
                        bits.push(format!("(if b{i} {mask} 0)"));
                    }
                    (
                        format!("(fn [v] (let [{lift}] s{}))", names.len()),
                        format!(
                            "(fn [v] (if (set? v) (let [{bindings}] (if (eq (count v) (suss.core/+ {})) (bor {}) {failure})) {failure}))",
                            counts.join(" "),
                            bits.join(" ")
                        ),
                    )
                } else {
                    let mut lift = failure.clone();
                    let mut project = failure.clone();
                    for i in (0..names.len()).rev() {
                        lift = format!("(if (eq v {i}) (get symbols{id} {i}) {lift})");
                        project = format!("(if (eq v (get symbols{id} {i})) {i} {project})");
                    }
                    (
                        format!("(fn [v] {lift})"),
                        format!(
                            "(fn [v] (if (suss.core/instance? keyword-class v) {project} {failure}))"
                        ),
                    )
                }
            } else {
                match &node.shape {
                    Shape::Scalar(_)
                    | Shape::String
                    | Shape::Resource { .. }
                    | Shape::ErrorContext
                    | Shape::Reader { .. } => ("(fn [v] v)".into(), "(fn [v] v)".into()),
                    Shape::Product {
                        fields,
                        record: true,
                    } => {
                        source.push_str(&format!(
                            "keys{id} (arr {})\n",
                            fields
                                .iter()
                                .map(|(name, _, _)| format!(":{}", name.as_ref().unwrap()))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ));
                        let mut lift = "empty-map".to_owned();
                        for (i, _) in fields.iter().enumerate() {
                            lift = format!("(assoc {lift} (get keys{id} {i}) (get v {i}))");
                        }
                        let name = node.declaration
                            .and_then(|id| records.get(&id.index()))
                            .ok_or_else(|| aot::error(
                                "Prepare record bindings with the selected WIT world before assembly",
                            ))?;
                        lift = format!("(suss.wit/map->{name} {lift})");
                        let predicate = format!("(suss.core/instance? suss.wit/{name} v)");
                        let checks = fields
                            .iter()
                            .enumerate()
                            .rev()
                            .fold("true".to_owned(), |rest, (i, _)| {
                                format!("(if (has v (get keys{id} {i})) {rest} false)")
                            });
                        let values = fields
                            .iter()
                            .enumerate()
                            .map(|(i, (_, _, child))| {
                                format!("(p{child} (lookup v (get keys{id} {i})))")
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        (
                            format!("(fn [v] {lift})"),
                            format!(
                                "(fn [v] (if {predicate} (if (same (count v) {}) (if {checks} (arr {values}) {failure}) {failure}) {failure}))",
                                fields.len()
                            ),
                        )
                    }
                    Shape::Product { fields, .. }
                        if matches!(kind(id), Some(TypeDefKind::Tuple(_))) =>
                    {
                        tuple(fields, &failure)
                    }
                    Shape::Product {
                        fields,
                        record: false,
                    } => {
                        let values = fields
                            .iter()
                            .enumerate()
                            .map(|(i, (_, _, child))| format!("(p{child} (vs 2 parts {i}))"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let vector = format!(
                            "(let [parts (vs 1 v 0)] (if (same (vs 3 parts 0) {}) (arr {values}) {failure}))",
                            fields.len()
                        );
                        let project = if let Some((_, kind)) =
                            node.fixed_element.and_then(|child| self.packed(child))
                        {
                            format!(
                                "(fn [v] (let [v (vs 4 v {kind})] (if (suss.bootstrap/packed-array? v) (if (suss.bootstrap/object-array? v) {failure} (if (same (alen v) {}) v {failure})) {vector})))",
                                fields.len()
                            )
                        } else {
                            format!("(fn [v] {vector})")
                        };
                        ("(fn [v] (vs 0 v 0))".into(), project)
                    }
                    Shape::List {
                        map: true, element, ..
                    } => {
                        let Shape::Product { fields, .. } = &self.nodes[*element].shape else {
                            unreachable!()
                        };
                        let key = fields[0].2;
                        let value = fields[1].2;
                        let write = format!(
                            "(put out i (arr (p{key} (key entry)) (p{value} (val entry))))"
                        );
                        let step = format!(
                            "(let [entry (first entries)] {write} (recur (next entries) (suss.core/+ i 1)))"
                        );
                        ("(fn [v] (loop [i 0 out empty-map] (if (suss.core/< i (alen v)) (let [entry (get v i)] (recur (suss.core/+ i 1) (assoc out (nth entry 0) (nth entry 1)))) out)))".into(),
                        format!("(fn [v] (if (map? v) (let [out (alloc (count v))] (loop [entries (seq v) i 0] (if entries {step} out))) {failure}))"))
                    }
                    Shape::List { element, .. } => {
                        let values = format!(
                            "(let [parts (vs 1 v 0) n (vs 3 parts 0) out (alloc n)] (loop [i 0] (if (suss.core/< i n) (do (put out i (p{element} (vs 2 parts i))) (recur (suss.core/+ i 1))) out)))"
                        );
                        let project = if let Some((_, kind)) = self.packed(*element) {
                            format!(
                                "(fn [v] (let [v (vs 4 v {kind})] (if (suss.bootstrap/packed-array? v) (if (suss.bootstrap/object-array? v) {failure} v) {values})))"
                            )
                        } else {
                            format!("(fn [v] {values})")
                        };
                        ("(fn [v] (vs 0 v 0))".into(), project)
                    }
                    Shape::Variant { cases, .. }
                        if matches!(kind(id), Some(TypeDefKind::Option(_))) =>
                    {
                        let payload = cases[1].1.unwrap();
                        option(
                            payload,
                            matches!(kind(payload), Some(TypeDefKind::Option(_))),
                        )
                    }
                    Shape::Variant { cases, .. }
                        if matches!(kind(id), Some(TypeDefKind::Result(_))) =>
                    {
                        result(cases, &failure)
                    }
                    Shape::Variant { cases, .. } => {
                        source.push_str(&format!(
                            "tags{id} (arr {})\n",
                            cases
                                .iter()
                                .map(|(name, _)| format!(":{name}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ));
                        let mut lift = failure.clone();
                        let mut project = failure.clone();
                        for (i, (_, child)) in cases.iter().enumerate().rev() {
                            let lifted = if child.is_some() {
                                format!("(arr (get tags{id} {i}) (get v 1))")
                            } else {
                                format!("(arr (get tags{id} {i}))")
                            };
                            lift = format!("(if (same (get v 0) {i}) (vs 0 {lifted} 0) {lift})");
                            let projected = child
                                .map(|child| format!("(p{child} (vs 2 parts 1))"))
                                .unwrap_or_else(|| "nil".into());
                            project = format!(
                                "(if (eq tag (get tags{id} {i})) (if (same n {}) (arr {i} {projected}) {failure}) {project})",
                                if child.is_some() { 2 } else { 1 }
                            );
                        }
                        (
                            format!("(fn [v] {lift})"),
                            format!(
                                "(fn [v] (let [parts (vs 1 v 0) n (vs 3 parts 0)] (if (suss.core/> n 0) (let [tag (vs 2 parts 0)] (if (suss.core/instance? keyword-class tag) {project} {failure})) {failure})))"
                            ),
                        )
                    }
                }
            };
            source.push_str(&format!("l{id} {lift}\np{id} {project}\n"));
        }
        source.push_str("] (arr ");
        for id in 0..self.nodes.len() {
            source.push_str(&format!("l{id} p{id} "));
        }
        source.push_str(extra);
        source.push_str("))");
        Ok(source)
    }
}
