//! Public nominal HIR/IR guards and phase/name isolation. Runtime/source behavior
//! is independently executed by runtime_abi and native persistent-session tests.
use suss_compile::{
    portable::{
        self,
        hir::{Expression, Hir, Literal, NativeKind, Nominal, Type},
        ir,
        resolve::{Environment, Phase},
    },
    runtime_abi,
};

#[test]
fn nominal_public_hir_and_ir_reject_bad_shapes_before_emission() {
    let value = Hir {
        source: None,
        span: 2..5,
        metadata: vec![],
        ty: Type::Nil,
        kind: std::sync::Arc::new(Expression::Literal(Literal::Nil)),
    };
    for operation in [
        Nominal::Class,
        Nominal::Construct,
        Nominal::Instance,
        Nominal::SameNominalType,
        Nominal::Field(usize::MAX),
        Nominal::FieldSet(usize::MAX),
        Nominal::Key(usize::MAX),
        Nominal::Dispatcher,
        Nominal::LiveDispatcher,
        Nominal::NativeMarker(NativeKind::Nil),
        Nominal::NativeSet(NativeKind::Default),
        Nominal::Set,
        Nominal::Marker,
        Nominal::Satisfies,
    ] {
        let invalid = Hir {
            source: None,
            span: 1..9,
            metadata: vec![],
            ty: operation.result(),
            kind: std::sync::Arc::new(Expression::Nominal {
                operation,
                arguments: vec![],
            }),
        };
        assert!(ir::lower(&invalid).is_err(), "{operation:?}");
    }
    let invalid_descriptor = Hir {
        source: None,
        span: 1..9,
        metadata: vec![],
        ty: Type::Value,
        kind: std::sync::Arc::new(Expression::Nominal {
            operation: Nominal::Descriptor(0),
            arguments: vec![value.clone()],
        }),
    };
    assert!(ir::lower(&invalid_descriptor).is_err());
    let valid = Hir {
        source: None,
        span: 1..9,
        metadata: vec![],
        ty: Type::Value,
        kind: std::sync::Arc::new(Expression::Nominal {
            operation: Nominal::Array,
            arguments: vec![value],
        }),
    };
    let graph = ir::lower(&valid).unwrap();
    ir::verify(&graph).unwrap();
    for operation in [
        Nominal::Descriptor(0),
        Nominal::Field(usize::MAX),
        Nominal::FieldSet(usize::MAX),
        Nominal::Set,
        Nominal::Marker,
    ] {
        let mut malformed = graph.clone();
        let instruction = malformed
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.instructions)
            .find(|instruction| matches!(instruction.operation, ir::Operation::Nominal { .. }))
            .unwrap();
        let ir::Operation::Nominal {
            operation: target, ..
        } = &mut instruction.operation
        else {
            unreachable!()
        };
        *target = operation;
        assert!(ir::verify(&malformed).is_err(), "{operation:?}");
        assert!(portable::compile_ir(&malformed).is_err());
    }
}

#[test]
fn nominal_compiler_keys_are_phase_isolated_stable_and_inaccessible_to_source() {
    let environment = Environment::default();
    let source = "(defprotocol Reader (read-it [this])) (deftype Read [value] Reader (read-it [this] value))";
    let runtime = portable::prepare_fragment(source, &environment, Phase::Runtime).unwrap();
    let macro_phase = portable::prepare_fragment(source, &environment, Phase::Macro).unwrap();
    for (fragment, phase) in [(&runtime, Phase::Runtime), (&macro_phase, Phase::Macro)] {
        runtime_abi::verify_artifact(&fragment.wasm, &runtime_abi::Manifest::default()).unwrap();
        assert!(fragment.cells.iter().all(|cell| cell.phase() == phase));
        let keys = fragment
            .cells
            .iter()
            .filter(|cell| cell.namespace() == "suss.internal.protocol-keys")
            .collect::<Vec<_>>();
        // Protocol value marker, direct-name marker and method key.
        assert_eq!(keys.len(), 3);
        for key in keys {
            assert!(
                portable::compile_in(&key.import_name(), &fragment.environment, phase).is_err()
            );
        }
    }
    let redeclared = portable::prepare_fragment(
        "(defprotocol Reader (read-it [this]))",
        &runtime.environment,
        Phase::Runtime,
    )
    .unwrap();
    let keys = |environment: &Environment| {
        environment
            .cells()
            .into_iter()
            .filter(|cell| cell.namespace() == "suss.internal.protocol-keys")
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&runtime.environment), keys(&redeclared.environment));
    assert_ne!(keys(&runtime.environment), keys(&macro_phase.environment));
}

#[test]
fn live_protocol_cell_reference_rejects_forged_hir_and_ir_result_types() {
    let mut environment = Environment::default();
    let global = environment
        .declare_cell(Phase::Runtime, "user", "read")
        .unwrap();
    let mut hir = Hir {
        source: None,
        span: 1..4,
        metadata: vec![],
        ty: Type::Number,
        kind: std::sync::Arc::new(Expression::GlobalCell(global)),
    };
    assert!(
        ir::lower(&hir)
            .unwrap_err()
            .message
            .contains("cell-reference")
    );
    hir.ty = Type::Value;
    let mut function = ir::lower(&hir).unwrap();
    ir::verify(&function).unwrap();
    let result = function.blocks[0].instructions[0].result;
    function.values[result.0].ty = Type::Bool;
    assert!(ir::verify(&function).is_err());
}

#[test]
fn mutable_field_assignment_rejects_immutable_flags_and_shadowing_locals() {
    let prefix = "(defprotocol P (read [this]) (write [this v])) ";
    for field in [
        "x",
        "^{:mutable false} x",
        "^{:mutable nil} x",
        "^number x",
        "^{:file \"fields.sus\" :line 2 :column 3 :end-line 2 :end-column 4} x",
        "^{:mutable false} ^:mutable x",
    ] {
        let source =
            format!("{prefix}(deftype T [{field}] P (read [this] x) (write [this v] (set! x v)))");
        let error = portable::compile(&source).unwrap_err();
        assert!(
            error.message.contains("immutable field"),
            "{source}: {error:?}"
        );
    }
    for body in [
        "(let [x 0] (set! x v))",
        "((fn [x] (set! x v)) 0)",
        "(set! this v)",
        "(set! v 0)",
    ] {
        let source =
            format!("{prefix}(deftype T [^:mutable x] P (read [this] x) (write [this v] {body}))");
        assert!(
            portable::compile(&source)
                .unwrap_err()
                .message
                .contains("local"),
            "{source}"
        );
    }
    assert!(
        portable::compile("(deftype T [^:unknown x])")
            .unwrap_err()
            .message
            .contains("Unsupported type field attribute")
    );
    // Indexing-reader facts must survive macro transport without rejecting an
    // ordinary field or obscuring its actual mutation flag.
    portable::compile(&format!("{prefix}(deftype T [^{{:file \"fields.sus\" :line 2 :column 3 :end-line 2 :end-column 4 :mutable true}} x] P (read [this] x) (write [this v] (set! x v)))")).unwrap();
    // Scope metadata does not leak out of a method into unrelated local bindings.
    assert!(portable::compile(&format!("{prefix}(deftype T [^:mutable x] P (read [this] x) (write [this v] (set! x v))) (let [x 1] (set! x 2))")).is_err());
}

#[test]
fn implements_bootstrap_uses_phase_local_protocol_keys_and_located_diagnostics() {
    let environment = Environment::default();
    let source = "(defprotocol Probe (read [x])) (deftype Item [] Probe (read [x] 1)) (implements? Probe (Item.))";
    for phase in [Phase::Runtime, Phase::Macro] {
        let fragment = portable::prepare_fragment(source, &environment, phase).unwrap();
        runtime_abi::verify_artifact(&fragment.wasm, &runtime_abi::Manifest::default()).unwrap();
        assert!(fragment.cells.iter().all(|cell| cell.phase() == phase));
        assert!(
            portable::compile_in("(implements? Probe nil)", &fragment.environment, phase).is_ok()
        );
        let other = if phase == Phase::Runtime {
            Phase::Macro
        } else {
            Phase::Runtime
        };
        assert!(
            portable::compile_in("(implements? Probe nil)", &fragment.environment, other).is_err()
        );
        for source in [
            "(implements? Probe)",
            "(implements? Probe nil 1)",
            "(implements? Missing nil)",
            "(implements? (do Probe) nil)",
        ] {
            let error = portable::compile_in(source, &fragment.environment, phase).unwrap_err();
            assert!(error.span.end <= source.len());
            assert!(error.span.start < error.span.end);
        }
    }
}
