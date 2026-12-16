use super::*;
#[test]
fn structural_long_vectors_preserve_wide_signed_values_after_gc() {
    let values = vec![i64::MIN, -9007199254740993, -1073741825, 0, 1073741824,
        9007199254740993, i64::MAX];
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let bridge = FormBridge::new(&mut session).unwrap();
        let value = {
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let root = graph.recipe(Recipe::LongVector(values.clone())).unwrap();
            graph.materialize(root).unwrap()
        };
        session.collect().unwrap();
        let form = bridge.read(&mut session, &value, 0..0).unwrap();
        let Kind::Vector(fields) = &form.kind else { panic!("long vector"); };
        assert_eq!(fields.iter().map(|form| match form.kind {
            Kind::Long(value) => value, _ => panic!("exact signed long"),
        }).collect::<Vec<_>>(), values);
    }
}
#[test]
fn binding_index_transport_preserves_delimiters_empty_names_and_utf16_offsets() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let mut names = ["\u{e000}", "a b", "\u{10000}", "a\0b", ""];
    let value = {
        let _budget = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let root = graph.name_index(&mut names).unwrap();
        graph.materialize(root).unwrap()
    };
    session.collect().unwrap();
    let actual = bridge.read(&mut session, &value, 0..0).unwrap();
    let Kind::Vector(parts) = &actual.kind else { panic!("packed index") };
    assert_eq!(parts.len(), 2);
    assert!(matches!(&parts[0].kind, Kind::String(units)
        if units == &[97, 0, 98, 97, 32, 98, 0xd800, 0xdc00, 0xe000]));
    let Kind::Vector(offsets) = &parts[1].kind else { panic!("UTF-16 boundaries") };
    assert_eq!(offsets.iter().map(|form| match form.kind {
        Kind::Long(value) => value,
        _ => panic!("exact integral offset"),
    }).collect::<Vec<_>>(), [0, 0, 3, 6, 8, 9]);
}
#[test]
fn binding_index_sort_uses_guest_string_order_and_stops_on_budget_error() {
    let mut names = ["\u{e000}", "z", "\u{10000}", "a b", "a\0b", ""];
    let mut scratch = names;
    let mut charged = 0;
    sort_binding_names(&mut names, &mut scratch, &mut |work| { charged += work; Ok(()) }).unwrap();
    assert_eq!(names, ["", "a\0b", "a b", "z", "\u{10000}", "\u{e000}"]);
    assert!(charged > names.len());
    let mut comparisons = 0;
    let error = sort_binding_names(&mut names, &mut scratch, &mut |_| {
        comparisons += 1;
        Err(SessionError::Host(wasmtime::Error::msg("budget sentinel")))
    }).unwrap_err();
    let SessionError::Host(error) = error else { panic!("original typed host error") };
    assert_eq!(error.to_string(), "budget sentinel");
    assert_eq!(comparisons, 1);
}
fn number(bits: u64) -> Form {
    Form {
        span: 0..0,
        metadata: vec![],
        kind: Kind::Number(f64::from_bits(bits)),
    }
}
#[test]
fn owned_normalized_metadata_fuel_failure_preserves_input_and_retry_recovers() {
    const MARKER: &str = "owned-prefix-marker";
    fn marker_emitted(graph: &AnalysisGraph<'_, '_>) -> bool {
        graph.recipes.iter().flatten().any(|recipe| {
            matches!(recipe, Recipe::Form(Form { kind: Kind::Symbol(symbol), .. })
                if symbol.namespace.is_none() && symbol.name == MARKER)
        })
    }
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    // Marker exists only inside metadata. Raw-key planning and normalization
    // do not emit Recipe::Form, so observing it witnesses owned Work::Visit.
    let source = format!("^{{:owned [owned-prefix-marker {}]}} [17]",
        (0..64).map(|n| format!("tail-{n}")).collect::<Vec<_>>().join(" "));
    let form = suss_reader::forms::read_forms(&source).unwrap().remove(0);
    let original = form.clone();
    let full_cost = {
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let operation = graph.session.operation_budget_scope().unwrap();
        let before = graph.session.operation_fuel_remaining().unwrap();
        graph.form(&form, 0).unwrap();
        assert!(marker_emitted(&graph));
        let cost = before - graph.session.operation_fuel_remaining().unwrap();
        drop(operation);
        cost
    };
    // Find the first allowance at which the owned marker has been published.
    // Traversal is native/deterministic; each probe has a fresh graph/interner.
    // This avoids a slow unit-by-unit fuel sweep or timing-based IRQ injection.
    let (mut low, mut high) = (0u64, full_cost);
    while low < high {
        let fuel = low + (high - low) / 2;
        session.set_operation_fuel(fuel);
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let operation = graph.session.operation_budget_scope().unwrap();
        if let Err(error) = graph.form(&form, 0) {
            assert!(matches!(error, SessionError::Trap(ref error)
                if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel))
                || matches!(error, SessionError::Compile(ref error)
                    if error.message.contains("all fuel consumed")), "{error:?}");
        }
        let reached = marker_emitted(&graph);
        drop(operation);
        if reached { high = fuel; } else { low = fuel + 1; }
    }
    assert!(low < full_cost, "fixture needs owned work after its first marker");
    session.set_operation_fuel(low);
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let operation = graph.session.operation_budget_scope().unwrap();
    let error = graph.form(&form, 0).unwrap_err();
    assert!(matches!(error, SessionError::Trap(ref error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)));
    assert!(marker_emitted(&graph), "must reach owned normalized-metadata traversal");
    assert_eq!(form, original, "failed import cannot consume borrowed source");
    drop(operation);

    graph.session.set_operation_fuel(crate::portable::DEFAULT_OPERATION_FUEL);
    let retry_operation = graph.session.operation_budget_scope().unwrap();
    let root = graph.form(&form, 0).unwrap();
    assert_eq!(form, original);
    let value = graph.materialize(root).unwrap();
    drop(retry_operation);
    graph.session.collect().unwrap();
    let check = graph.session.eval(r#"
      (fn [v] [(= (nth v 0) 17)
                (= (first (:owned (meta v))) 'owned-prefix-marker)
                (= (count (:owned (meta v))) 65)
                (= (last (:owned (meta v))) 'tail-63)])
    "#).unwrap();
    let result = graph.session.invoke(&check, &[&value]).unwrap();
    assert_eq!(crate::portable_repl::display(graph.session, &result).unwrap(),
        "[true true true true]");
}

#[test]
fn borrowed_body_and_owned_metadata_cold_utf16_leaves_are_independent_copies() {
    fn plain(span: std::ops::Range<usize>, kind: Kind) -> Form {
        Form { span, metadata: Vec::new(), kind }
    }
    let body_units = vec![0, 0xd800, 97, 0xdc00, 0xffff];
    let metadata_units = vec![0xdc00, 0, 0xd800, 0xd83d, 0xde00];
    let mut form = Form {
        span: 10..90,
        metadata: vec![plain(10..40, Kind::Map(vec![
            plain(11..18, Kind::Keyword(suss_reader::Keyword::new("payload"))),
            plain(19..39, Kind::String(metadata_units.clone())),
        ]))],
        kind: Kind::Vector(vec![plain(50..89, Kind::String(body_units.clone()))]),
    };
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    // No priming: body is borrowed, normalized metadata is an owned form, and
    // distinct strings ensure neither leaf can be substituted by the other's hit.
    let root = graph.form(&form, 0).unwrap();
    let Kind::Vector(body) = &mut form.kind else { unreachable!() };
    let Kind::String(units) = &mut body[0].kind else { unreachable!() };
    units.fill(88);
    let Kind::Map(pairs) = &mut form.metadata[0].kind else { unreachable!() };
    let Kind::String(units) = &mut pairs[1].kind else { unreachable!() };
    units.fill(89);

    let value = graph.materialize(root).unwrap();
    graph.session.collect().unwrap();
    let extract = graph.session.eval("(fn [v] [(nth v 0) (:payload (meta v))])").unwrap();
    let result = graph.session.invoke(&extract, &[&value]).unwrap();
    let decoded = bridge.read(graph.session, &result, 0..1).unwrap();
    let Kind::Vector(items) = &decoded.kind else { panic!("string pair") };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, Kind::String(body_units));
    assert_eq!(items[1].kind, Kind::String(metadata_units));
}
#[test]
fn shared_dag_validation_charges_each_dependency_edge_once() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let value = {
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let scalar = graph.scalar(Literal::Number(42.0)).unwrap();
        let root = graph.vector(&[scalar, scalar]).unwrap();
        // Two unique nodes require entry/finish charges (4), and both
        // dependency edges require a charge (2). The second scalar edge
        // must not revalidate the already-checked node. Occurrence work
        // still charges both edges plus the two actual constructions (4).
        graph.materialize(root).unwrap()
    };
    session.collect().unwrap();
    let Kind::Vector(values) = bridge.read(&mut session, &value, 0..1).unwrap().into_parts().2 else {
        panic!("Expected shared scalar vector");
    };
    assert_eq!(values.len(), 2);
    assert!(values.iter().all(|value| value.kind == Kind::Number(42.0)));
}
#[test]
fn exact_namespace_identity_hits_charge_lookup_not_snapshot_size() {
    let mut session = Session::new_macro().unwrap();
    session.eval("(def namespace-identity-revision-probe 17)").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let snapshot = session.compilation_snapshot();
    let mut small = SourceNamespace::capture(
        &snapshot.environment, portable::resolve::Phase::Macro,
    );
    // Keep actual immutable namespace facts; change only ordinary aliases.
    let mut large = small.clone();
    for index in 0..128 {
        large.aliases.insert(format!("identity-probe-{index}"), "identity.target".into());
    }
    // Keep namespace text equal so the comparison isolates fact count.
    small.aliases.clear();
    let small = Arc::new(small);
    let large = Arc::new(large);
    let equal_content = Arc::new(large.as_ref().clone());
    let mut changed_revision = large.as_ref().clone();
    let global = changed_revision.declarations.keys().next().unwrap().clone();
    let definition = changed_revision.declarations[&global].clone();
    changed_revision.declarations.insert(global, Arc::new(definition.as_ref().clone()));
    let changed_revision = Arc::new(changed_revision);

    let _request = session.operation_budget_scope().unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let small_root = graph.namespace(&small, 0).unwrap();
    let large_root = graph.namespace(&large, 0).unwrap();
    assert_ne!(small_root, large_root);
    assert_eq!(large_root, graph.namespace(&equal_content, 0).unwrap());
    assert_ne!(large_root, graph.namespace(&changed_revision, 0).unwrap());
    // These caches are native recipe identities, not retained guest roots.
    // Measure only repeated lookups after the initial recipe build.
    let recipes = graph.recipes.len();
    let jobs = graph.jobs.len();
    let before = graph.session.operation_fuel_remaining().unwrap();
    for _ in 0..16 {
        assert_eq!(small_root, graph.namespace(&small, 0).unwrap());
    }
    let after_small = graph.session.operation_fuel_remaining().unwrap();
    for _ in 0..16 {
        assert_eq!(large_root, graph.namespace(&large, 0).unwrap());
    }
    let after_large = graph.session.operation_fuel_remaining().unwrap();
    let small_cost = before - after_small;
    let large_cost = after_small - after_large;
    assert!(small_cost >= 16, "identity hits must still charge lookup work");
    assert_eq!(large_cost, small_cost,
        "exact identity hits must not charge traversal of namespace facts");
    assert_eq!(graph.recipes.len(), recipes);
    assert_eq!(graph.jobs.len(), jobs);

    // Cancellation must be observed even on the already-populated fast path.
    let interrupt = graph.session.host_work_interrupt();
    interrupt.store(true, std::sync::atomic::Ordering::SeqCst);
    let error = graph.namespace(&large, 0).unwrap_err();
    assert!(error.is_interrupt());
    assert_eq!(graph.session.operation_fuel_remaining().unwrap(), 0);
    assert_eq!(graph.recipes.len(), recipes);
    assert_eq!(graph.jobs.len(), jobs);
    drop(graph);
    drop(_request);

    // A separate operation recovers with the default unchanged allowance.
    let _request = session.operation_budget_scope().unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let root = graph.namespace(&large, 0).unwrap();
    assert_eq!(root, graph.namespace(&large, 0).unwrap());
}

#[test]
fn namespace_snapshots_share_only_when_all_facts_and_declaration_revisions_match() {
    let mut session = Session::new_macro().unwrap();
    session.eval("(def namespace-cache-value 17)").unwrap();
    let snapshot = session.compilation_snapshot();
    let source = Arc::new(SourceNamespace::capture(
        &snapshot.environment,
        portable::resolve::Phase::Macro,
    ));
    let same_revision = Arc::new(source.as_ref().clone());
    assert_eq!(
        NamespaceKey::new(&source),
        NamespaceKey::new(&same_revision)
    );

    let target = source.declarations.keys().next().unwrap().clone();
    for field in 0..11 {
        let mut changed = source.as_ref().clone();
        match field {
            0 => changed.namespace.push_str(".different"),
            1 => {
                changed.aliases.insert("probe".into(), "other".into());
            }
            2 => {
                changed.refers.insert("probe".into(), target.clone());
            }
            3 => {
                changed.used_refers.insert("probe".into());
            }
            4 => {
                changed.renamed_refers.insert("probe".into());
            }
            5 => {
                changed.excluded_core.insert("probe".into());
            }
            6 => {
                changed.macro_aliases.insert("probe".into(), "other".into());
            }
            7 => {
                changed
                    .macro_refers
                    .insert("probe".into(), ("other".into(), "macro".into()));
            }
            8 => {
                changed.used_macro_refers.insert("probe".into());
            }
            9 => {
                changed.renamed_macro_refers.insert("probe".into());
            }
            10 => {
                if !changed.identities.remove(&target) {
                    changed.identities.insert(target.clone());
                }
            }
            _ => unreachable!(),
        }
        assert_ne!(
            NamespaceKey::new(&source),
            NamespaceKey::new(&Arc::new(changed)),
            "namespace field {field}"
        );
    }

    let mut changed_facts = source.as_ref().clone();
    changed_facts.excluded_core.insert("cache-probe".into());
    let changed_facts = Arc::new(changed_facts);
    assert_ne!(
        NamespaceKey::new(&source),
        NamespaceKey::new(&changed_facts)
    );

    let mut changed_revision = source.as_ref().clone();
    let (global, definition) = changed_revision
        .declarations
        .iter()
        .find(|(global, _)| global.name() == "namespace-cache-value")
        .map(|(global, definition)| (global.clone(), definition.clone()))
        .expect("captured definition revision");
    changed_revision
        .declarations
        .insert(global, Arc::new(definition.as_ref().clone()));
    let changed_revision = Arc::new(changed_revision);
    assert_ne!(
        NamespaceKey::new(&source),
        NamespaceKey::new(&changed_revision)
    );

    let bridge = FormBridge::new(&mut session).unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let original = graph.namespace(&source, 0).unwrap();
    let same = graph.namespace(&same_revision, 0).unwrap();
    let changed = graph.namespace(&changed_facts, 0).unwrap();
    let new_revision = graph.namespace(&changed_revision, 0).unwrap();
    assert_eq!(
        original, same,
        "same source revision should reuse its graph root"
    );
    assert_ne!(
        original, changed,
        "different namespace facts must remain distinct"
    );
    assert_ne!(
        original, new_revision,
        "different declaration Arc is a new revision"
    );
    assert_eq!(graph.namespace_contents.len(), 3);
    assert_eq!(graph.namespaces.len(), 4);
    graph.materialize(original).unwrap();
    assert!(matches!(
        graph.recipes[original].as_ref(),
        Some(Recipe::Map(_))
    ));
    assert!(graph.maps.values().any(|value| *value == original));
    assert!(matches!(
        graph.recipes[changed].as_ref(),
        Some(Recipe::Map(_))
    ));
    assert!(matches!(
        graph.recipes[new_revision].as_ref(),
        Some(Recipe::Map(_))
    ));
}
#[test]
fn task_map_slot_keeps_alias_on_a_canonical_map_cache_hit() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let value = graph.scalar(Literal::Number(17.0)).unwrap();
    let canonical = graph.map(vec![("value", value)]).unwrap();
    let map_count = graph.maps.len();

    // A task slot is already charged by task(); simulate only its reserved
    // recipe storage so this test isolates the final-root cache behavior.
    graph.charge(0).unwrap();
    let slot = graph.recipes.len();
    graph.recipes.push(None);
    assert_eq!(
        graph
            .map_in_task_slot(slot, vec![("value", value)])
            .unwrap(),
        slot
    );
    assert!(
        matches!(graph.recipes[slot].as_ref(), Some(Recipe::Alias(target)) if *target == canonical)
    );
    assert_eq!(graph.maps.len(), map_count);
}

#[test]
fn declaration_metadata_builds_keep_budgets_and_revision_independence() {
    let mut session = Session::new_macro().unwrap();
    session.eval("(def ^{:doc \"retained\"} review-retained 17)").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let snapshot = session.compilation_snapshot();
    let namespace = SourceNamespace::capture(&snapshot.environment, portable::resolve::Phase::Macro);
    let (global, source) = namespace.declarations.iter()
        .find(|(global, _)| global.name() == "review-retained")
        .map(|(global, source)| (global.clone(), source.clone())).unwrap();
    let build = |session: &mut SessionHost<'_>, source: &Arc<portable::resolve::DefinitionInfo>| {
        let _request = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, session);
        let root = graph.declaration(&global, Some(source), 0).unwrap();
        assert_eq!(root, graph.declaration(&global, Some(source), 0).unwrap(),
            "same-revision recipe sharing remains local to a build");
        graph.materialize(root).unwrap()
    };
    let left = build(&mut session, &source);
    session.collect().unwrap();
    session.set_operation_fuel(1);
    let graph_error = {
        let _request = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        graph.declaration(&global, Some(&source), 0).unwrap_err()
    };
    assert!(graph_error.to_string().to_lowercase().contains("fuel"));
    // Repeated builds after success retain the same admission constraints.
    for _ in 0..2 {
        session.set_operation_fuel(10_000_000);
        let materialization_error = {
            let construction_request = session.operation_budget_scope().unwrap();
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let root = graph.declaration(&global, Some(&source), 0).unwrap();
            drop(construction_request);
            graph.session.set_operation_fuel(1);
            let _request = graph.session.operation_budget_scope().unwrap();
            graph.materialize(root).unwrap_err()
        };
        assert!(materialization_error.to_string().to_lowercase().contains("fuel"));
    }
    session.set_operation_fuel(10_000_000);
    let other = Arc::new(source.as_ref().clone());
    {
        let _request = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let original = graph.declaration(&global, Some(&source), 0).unwrap();
        let distinct = graph.declaration(&global, Some(&other), 0).unwrap();
        assert_ne!(original, distinct, "equal data in distinct source Arcs remains a separate revision");
    }
    let right = build(&mut session, &other);
    let compare = session.eval("(fn [a b] (identical? (get a :meta) (get b :meta)))").unwrap();
    let result = session.invoke(&compare, &[&left, &right]).unwrap();
    assert_eq!(bridge.read(&mut session, &result, 0..1).unwrap().kind, Kind::Bool(false));
    let observe = session.eval("(fn [d] (get (get d :meta) :doc))").unwrap();
    for root in [&left, &right] {
        let value = session.invoke(&observe, &[root]).unwrap();
        assert_eq!(bridge.read(&mut session, &value, 0..1).unwrap().kind,
            Kind::String("retained".encode_utf16().collect()));
    }
    drop(right);
    drop(other);
    session.collect().unwrap();
    let fresh = build(&mut session, &source);
    let value = session.invoke(&observe, &[&fresh]).unwrap();
    assert_eq!(bridge.read(&mut session, &value, 0..1).unwrap().kind,
        Kind::String("retained".encode_utf16().collect()));
    let value = session.eval("review-retained").unwrap();
    assert_eq!(bridge.read(&mut session, &value, 0..1).unwrap().kind, Kind::Long(17));
}

#[test]
fn declaration_metadata_rebuilds_repeat_hash_callbacks_in_source_order() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def metadata-hash-log []) (def metadata-original-hash suss.core/hash) (def hash (fn [key] (do (if (number? key) (set! metadata-hash-log (conj metadata-hash-log key)) nil) (metadata-original-hash key))))").unwrap();
    session.eval("(def ^{:audit #{101 102 103 104 105 106 107 108 109}} review-callback-metadata 0)").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let snapshot = session.compilation_snapshot();
    let namespace = SourceNamespace::capture(&snapshot.environment, portable::resolve::Phase::Macro);
    let (global, source) = namespace.declarations.iter()
        .find(|(global, _)| global.name() == "review-callback-metadata")
        .map(|(global, source)| (global.clone(), source.clone())).unwrap();
    let mut baseline: Option<Vec<f64>> = None;
    for _ in 0..2 {
        session.eval("(set! metadata-hash-log [])").unwrap();
        let value = {
            let _request = session.operation_budget_scope().unwrap();
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let root = graph.declaration(&global, Some(&source), 0).unwrap();
            graph.materialize(root).unwrap()
        };
        session.collect().unwrap();
        let log = session.eval("(seq metadata-hash-log)").unwrap();
        let form = bridge.read(&mut session, &log, 0..1).unwrap();
        let Kind::List(items) = &form.kind else { panic!("nonempty numeric hash callback log") };
        let actual = items.iter().map(|item| {
            let Kind::Long(value) = &item.kind else { panic!("numeric hash key") };
            *value as f64
        }).collect::<Vec<_>>();
        // A declaration can contain more than one reader occurrence. Each
        // nine-item set occurrence must keep its complete textual order.
        assert!(!actual.is_empty());
        assert_eq!(actual.len() % 9, 0);
        for occurrence in actual.chunks_exact(9) {
            assert_eq!(occurrence, &[101.0, 102.0, 103.0, 104.0, 105.0, 106.0, 107.0, 108.0, 109.0]);
        }
        if let Some(expected) = &baseline {
            assert_eq!(&actual, expected, "later builds must repeat callback count and order");
        } else {
            baseline = Some(actual);
        }
        drop(value);
    }
}

#[test]
fn raw_splicing_forms_have_distinct_cache_identity_and_are_rejected_by_consumers() {
    let items = suss_reader::forms::read_forms("[:cljs [17]]").unwrap();
    let splice = Form {
        span: 0..1,
        metadata: vec![],
        kind: Kind::SplicingConditional(items.clone()),
    };
    let conditional = Form {
        span: 0..1,
        metadata: vec![],
        kind: Kind::Conditional(items.clone()),
    };
    let vector = Form {
        span: 0..1,
        metadata: vec![],
        kind: Kind::Vector(items),
    };
    assert_ne!(form_key(&splice).unwrap(), form_key(&conditional).unwrap());
    assert_ne!(form_key(&splice).unwrap(), form_key(&vector).unwrap());
    let nested = Form {
        span: 0..1,
        metadata: vec![],
        kind: Kind::List(vec![splice]),
    };
    assert!(
        validate_form_data(&nested, &mut |_| Ok(()))
            .unwrap_err()
            .to_string()
            .contains("resolved reader prefixes")
    );
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let error = bridge
        .quote(&mut session, nested)
        .err()
        .expect("raw splice must be rejected");
    assert!(error.to_string().contains("resolved reader prefixes"));
}
#[test]
fn new_parent_of_interned_large_child_fits_finite_fuel_without_discarded_copy() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let child = Form { span: 0..0, metadata: vec![], kind: Kind::String(vec![120; 65536]) };
    let parent = Form { span: 0..0, metadata: vec![], kind: Kind::Vector(vec![child.clone()]) };
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let operation = graph.session.operation_budget_scope().unwrap();
    let child_value = graph.form(&child, 0).unwrap();
    drop(operation);
    graph.session.set_operation_fuel(1_000_000);
    let operation = graph.session.operation_budget_scope().unwrap();
    let before = graph.session.operation_fuel_remaining().unwrap();
    let root = graph.form(&parent, 0).unwrap();
    eprintln!("new parent of interned child fuel: {}", before - graph.session.operation_fuel_remaining().unwrap());
    assert!(matches!(&graph.recipes[root], Some(Recipe::ReaderVector(values)) if values == &[child_value]));
    assert!(matches!(&parent.kind, Kind::Vector(values) if values.len() == 1 && values[0].kind == child.kind));
    drop(operation);
    graph.session.set_operation_fuel(crate::portable::DEFAULT_OPERATION_FUEL);
    let value = graph.materialize(root).unwrap();
    graph.session.collect().unwrap();
    let actual = bridge.read(graph.session, &value, 0..0).unwrap();
    assert!(matches!(&actual.kind, Kind::Vector(values) if values.len() == 1 && values[0].kind == child.kind));
}
#[test]
fn interned_large_literal_import_fits_finite_fuel_without_discarded_copy() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let form = Form {span:0..0,metadata:vec![],kind:Kind::String(vec![120;65536])};
    let first_operation = session.operation_budget_scope().unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let first = graph.form(&form,0).unwrap();
    drop(first_operation);
    graph.session.set_operation_fuel(1_000_000);
    let _operation = graph.session.operation_budget_scope().unwrap();
    let before = graph.session.operation_fuel_remaining().unwrap();
    let repeated = graph.form(&form,0);
    eprintln!("interned literal fuel spent: {}", before - graph.session.operation_fuel_remaining().unwrap());
    assert_eq!(repeated.unwrap(),first);
}
#[test]
fn bottom_up_scalar_and_reader_forms_share_recipe_keys() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let _request = session.operation_budget_scope().unwrap();
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    for (literal, kind) in [
        (Literal::Nil, Kind::Nil),
        (Literal::Bool(true), Kind::Bool(true)),
        (Literal::Number(-0.0), Kind::Number(-0.0)),
        (Literal::Number(f64::from_bits(0x7ff8_0000_0000_0001)), Kind::Number(f64::from_bits(0x7ff8_0000_0000_0001))),
        (Literal::String(vec![97, 0xd800]), Kind::String(vec![97, 0xd800])),
    ] {
        let scalar = graph.scalar(literal).unwrap();
        let form = Form { span: 100..200, metadata: vec![], kind };
        let count = graph.recipes.len();
        assert_eq!(scalar, graph.form(&form, 0).unwrap());
        assert_eq!(graph.recipes.len(), count);
    }
    let form = Form { span: 8..19, metadata: vec![], kind: Kind::String(vec![0xdc00, 98]) };
    let recipe = graph.form(&form, 0).unwrap();
    let count = graph.recipes.len();
    assert_eq!(recipe, graph.scalar(Literal::String(vec![0xdc00, 98])).unwrap());
    assert_eq!(graph.recipes.len(), count);
    let plus_zero = graph.scalar(Literal::Number(0.0)).unwrap();
    let minus_zero = graph.scalar(Literal::Number(-0.0)).unwrap();
    assert_ne!(plus_zero, minus_zero);
}

#[test]
fn bottom_up_keys_preserve_metadata_set_repetition_and_quote_alias_barrier() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def raw-key-hash-calls 0) (def raw-key-original-hash suss.core/hash) (def hash (fn [key] (do (set! raw-key-hash-calls (+ raw-key-hash-calls 1)) (raw-key-original-hash key))))").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let value = {
        let _request = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let form = suss_reader::forms::read_forms(
            "^{:nested #{101 102 103 104 105 106 107 108 109}} #{1 2 3 4 5 6 7 8 9}"
        ).unwrap().remove(0);
        let occurrence = graph.form(&form, 0).unwrap();
        assert_eq!(occurrence, graph.form(&form.clone(), 0).unwrap());
        assert!(matches!(graph.recipes[occurrence].as_ref(), Some(Recipe::Metadata { shape: MetadataShape::Set, .. })));
        // Same explicit sharing barrier as ast_record's quoted datum.
        let alias = graph.recipe(Recipe::Alias(occurrence)).unwrap();
        let root = graph.vector(&[occurrence, alias, alias]).unwrap();
        let value = graph.materialize(root).unwrap();
        assert!(matches!(graph.recipes[alias].as_ref(), Some(Recipe::Alias(target)) if *target == occurrence));
        value
    };
    session.collect().unwrap();
    let count = session.eval("raw-key-hash-calls").unwrap();
    // Direct occurrence and first alias each construct two nine-item sets;
    // the second alias reuses its result. Key interning executes no hashes.
    assert_eq!(bridge.read(&mut session, &count, 0..1).unwrap().kind, Kind::Long(36));
    let probe = session.eval("(fn [v] [(identical? (nth v 0) (nth v 1)) (identical? (nth v 1) (nth v 2))])").unwrap();
    let result = session.invoke(&probe, &[&value]).unwrap();
    let result = bridge.read(&mut session, &result, 0..1).unwrap();
    let Kind::Vector(items) = &result.kind else { panic!("identity projection") };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, Kind::Bool(false));
    assert_eq!(items[1].kind, Kind::Bool(true));
}

#[test]
fn reader_data_identity_preserves_number_bits_metadata_and_order() {
    assert_ne!(
        form_key(&number(0)).unwrap(),
        form_key(&number((-0.0f64).to_bits())).unwrap()
    );
    assert_ne!(
        form_key(&number(0x7ff8_0000_0000_0001)).unwrap(),
        form_key(&number(0x7ff8_0000_0000_0002)).unwrap()
    );
    let forms = suss_reader::forms::read_forms_with_source_metadata(
        "(a 1)\n(a 1)",
        Some("located.sus"),
    )
    .unwrap();
    assert_ne!(form_key(&forms[0]).unwrap(), form_key(&forms[1]).unwrap());
    let mut moved = number(42f64.to_bits());
    moved.span = 10..20;
    assert_eq!(
        form_key(&moved).unwrap(),
        form_key(&number(42f64.to_bits())).unwrap()
    );
    let forms = suss_reader::forms::read_forms("[1 2] [2 1]").unwrap();
    assert_ne!(form_key(&forms[0]).unwrap(), form_key(&forms[1]).unwrap());
    let wide = Form {
        span: 0..0,
        metadata: vec![],
        kind: Kind::Vector(vec![number(0); 4096]),
    };
    let mut wide_work = 0u64;
    validate_form_data(&wide, &mut |units| {
        wide_work += units;
        Ok(())
    })
    .unwrap();
    assert!(wide_work > 4096, "validation must meter every form node");
    let tagged = suss_reader::forms::read_forms("^:private x")
        .unwrap()
        .remove(0);
    let normalized_wide = Form {
        span: 0..0,
        metadata: vec![],
        kind: Kind::Vector(vec![tagged; 1024]),
    };
    let mut normalized_work = 0u64;
    validate_form_data(&normalized_wide, &mut |units| {
        normalized_work += units;
        Ok(())
    })
    .unwrap();
    assert!(
        normalized_work > 4096,
        "normalized metadata nodes must be metered"
    );
}
#[test]
fn shared_reader_data_matches_existing_canonical_transport_after_gc() {
    let mut session = Session::new_macro().unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let source = r#"^{:custom true} (a ^int x [1 -0.0 "a\ud800"])
        ^{:custom 42} #{:a :b}
        ^{:custom true} {:a 1 :b 2 :c 3 :d 4 :e 5 :f 6 :g 7 :h 8 :i 9}
        ^{:custom true} [] ^{:custom true} ()"#;
    let mut forms =
        suss_reader::forms::read_forms_with_source_metadata(source, Some("data.sus")).unwrap();
    forms.push(number(0x7ff8_0000_0000_0001));
    for form in forms {
        let expected = bridge.quote(&mut session, form.clone()).unwrap();
        let actual = {
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let first = graph.form(&form, 0).unwrap();
            assert_eq!(first, graph.form(&form.clone(), 0).unwrap());
            graph.materialize(first).unwrap()
        };
        session.collect().unwrap();
        let expected = bridge.read(&mut session, &expected, 0..1).unwrap();
        let actual = bridge.read(&mut session, &actual, 0..1).unwrap();
        assert_eq!(form_key(&actual).unwrap(), form_key(&expected).unwrap());
    }
}
#[test]
fn metadata_set_preserves_canonical_hash_callback_count_and_order() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def review-hash-effects 0) (def review-first-hash nil) (def review-original-hash suss.core/hash) (def hash (fn [key] (do (if (== review-hash-effects 0) (set! review-first-hash key) nil) (set! review-hash-effects (+ review-hash-effects 1)) (review-original-hash key))))").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    for (source, calls, first) in [
        ("^:private #{1 2 3 4 5 6 7 8 9}", 9, 1),
        (
            "^{:nested #{101 102 103 104 105 106 107 108 109}} #{1 2 3 4 5 6 7 8 9}",
            18,
            101,
        ),
        (
            "^{:nested #{101 102 103 104 105 106 107 108 109}} #{{201 1 202 2 203 3 204 4 205 5 206 6 207 7 208 8 209 9}}",
            19, // Nine map keys, nine metadata set elements and the map itself.
            201,
        ),
    ] {
        session.eval("(set! review-hash-effects 0)").unwrap();
        let form = suss_reader::forms::read_forms(source).unwrap().remove(0);
        let expected = bridge.quote(&mut session, form.clone()).unwrap();
        let count = session.eval("review-hash-effects").unwrap();
        assert_eq!(
            bridge.read(&mut session, &count, 0..1).unwrap().kind,
            Kind::Long(calls)
        );
        let first_key = session.eval("review-first-hash").unwrap();
        assert_eq!(
            bridge.read(&mut session, &first_key, 0..1).unwrap().kind,
            Kind::Long(first)
        );
        session.eval("(set! review-hash-effects 0)").unwrap();
        let actual = {
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let root = graph.form(&form, 0).unwrap();
            graph.materialize(root).unwrap()
        };
        session.collect().unwrap();
        let count = session.eval("review-hash-effects").unwrap();
        assert_eq!(
            bridge.read(&mut session, &count, 0..1).unwrap().kind,
            Kind::Long(calls)
        );
        let first_key = session.eval("review-first-hash").unwrap();
        assert_eq!(
            bridge.read(&mut session, &first_key, 0..1).unwrap().kind,
            Kind::Long(first)
        );
        assert_eq!(
            form_key(&bridge.read(&mut session, &actual, 0..1).unwrap()).unwrap(),
            form_key(&bridge.read(&mut session, &expected, 0..1).unwrap()).unwrap()
        );
    }
}
#[test]
fn duplicate_reader_collections_preserve_effects_and_occurrence_results() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def review-hash-effects 0) (def hash (fn [key] (do (set! review-hash-effects (+ review-hash-effects 1)) review-hash-effects)))").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let probe = session
        .eval("(fn [value index] (nth (nth value index) 0))")
        .unwrap();
    fn bitmaps(
        session: &mut SessionHost<'_>,
        bridge: &FormBridge,
        probe: &SessionValue,
        value: &SessionValue,
    ) -> Vec<u64> {
        (0..2)
            .map(|index| {
                let index = bridge
                    .scalar(session, &Literal::Number(index as f64))
                    .unwrap();
                let set = session.invoke(probe, &[value, &index]).unwrap();
                let map = session.data_fields(&set).unwrap()[1].clone();
                let root = session.data_fields(&map).unwrap()[2].clone();
                let bitmap = session.data_fields(&root).unwrap()[1].clone();
                let Kind::Long(bitmap) = bridge.read(session, &bitmap, 0..1).unwrap().kind
                else {
                    panic!("bitmap scalar");
                };
                (bitmap as f64).to_bits()
            })
            .collect()
    }
    for source in [
        "[[#{1 2 3 4 5 6 7 8 9}] [#{1 2 3 4 5 6 7 8 9}]]",
        "([#{1 2 3 4 5 6 7 8 9}] [#{1 2 3 4 5 6 7 8 9}])",
    ] {
        session.eval("(set! review-hash-effects 0)").unwrap();
        let form = suss_reader::forms::read_forms(source).unwrap().remove(0);
        let expected = bridge.quote(&mut session, form.clone()).unwrap();
        let expected_probe = bitmaps(&mut session, &bridge, &probe, &expected);
        assert_ne!(expected_probe[0], expected_probe[1]);
        session.eval("(set! review-hash-effects 0)").unwrap();
        let actual = {
            let mut graph = AnalysisGraph::new(&bridge, &mut session);
            let root = graph.form(&form, 0).unwrap();
            graph.materialize(root).unwrap()
        };
        session.collect().unwrap();
        let count = session.eval("review-hash-effects").unwrap();
        assert_eq!(
            bridge.read(&mut session, &count, 0..1).unwrap().kind,
            Kind::Long(18)
        );
        let actual_probe = bitmaps(&mut session, &bridge, &probe, &actual);
        assert_eq!(actual_probe, expected_probe);
    }
}
#[test]
fn compact_diamond_admission_rejects_before_reader_callbacks() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def review-diamond-effects 0) (def hash (fn [key] (do (set! review-diamond-effects (+ review-diamond-effects 1)) key)))").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let form = suss_reader::forms::read_forms("#{1 2 3 4 5 6 7 8 9}").unwrap().remove(0);
    let mut graph = AnalysisGraph::new(&bridge, &mut session);
    let leaf = graph.form(&form, 0).unwrap();
    let mut root = leaf;
    for _ in 0..16 {
        root = graph.recipe(Recipe::ReaderVector(vec![root, root])).unwrap();
    }
    // Fewer than 40 distinct recipes; validation and compact counting cost
    // far less than 50k. Their expanded frame work alone exceeds 300k.
    assert!(graph.recipes.len() < 40);
    graph.session.set_operation_fuel(50_000);
    let request = graph.session.operation_budget_scope().unwrap();
    let error = graph.materialize(root).unwrap_err();
    assert!(matches!(error, SessionError::Trap(ref error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)));
    assert_eq!(graph.session.operation_fuel_remaining().unwrap(), 0);
    drop(request);
    drop(graph);
    // The same allowance admits a genuinely small independent operation.
    let effects = session.eval("review-diamond-effects").unwrap();
    assert_eq!(bridge.read(&mut session, &effects, 0..1).unwrap().kind, Kind::Long(0));
    let small = {
        let request = session.operation_budget_scope().unwrap();
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let root = graph.scalar(Literal::Number(42.0)).unwrap();
        let result = graph.materialize(root).unwrap();
        drop(request);
        result
    };
    assert_eq!(bridge.read(&mut session, &small, 0..1).unwrap().kind, Kind::Number(42.0));
}
#[test]
fn reader_occurrence_work_bounds_fail_before_callbacks_and_allow_recovery() {
    let mut session = Session::new_macro().unwrap();
    session.enter_namespace("cljs.core").unwrap();
    session.eval("(def review-hash-effects 0) (def hash (fn [key] (do (set! review-hash-effects (+ review-hash-effects 1)) key)))").unwrap();
    let bridge = FormBridge::new(&mut session).unwrap();
    let form = suss_reader::forms::read_forms("[#{1 2 3 4 5 6 7 8 9} #{1 2 3 4 5 6 7 8 9}]")
        .unwrap()
        .remove(0);
    let error = {
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let root = graph.form(&form, 0).unwrap();
        graph.session.set_operation_fuel(1);
        graph.materialize(root).unwrap_err()
    };
    assert!(error.to_string().contains("fuel") || error.to_string().contains("Fuel"));
    session.set_operation_fuel(10_000_000);
    let count = session.eval("review-hash-effects").unwrap();
    assert_eq!(
        bridge.read(&mut session, &count, 0..1).unwrap().kind,
        Kind::Long(0)
    );
    let value = {
        let mut graph = AnalysisGraph::new(&bridge, &mut session);
        let root = graph.form(&form, 0).unwrap();
        graph.materialize(root).unwrap()
    };
    session.collect().unwrap();
    let count = session.eval("review-hash-effects").unwrap();
    assert_eq!(
        bridge.read(&mut session, &count, 0..1).unwrap().kind,
        Kind::Long(18)
    );
    assert!(matches!(
        bridge.read(&mut session, &value, 0..1).unwrap().kind,
        Kind::Vector(_)
    ));
}
