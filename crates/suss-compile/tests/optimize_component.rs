//! Execute Binaryen-optimized components produced by `compile -O` (including
//! `--opt-level Os` and `--closed-world`) and `optimize_component` (`suss run -O`).
use suss_compile::{
    portable::aot::optimize::{OptLevel, OptimizeConfig, optimize_component},
    portable_aot::{AotOptions, compile_file_with_options},
};
use suss_reader::Symbol;
use suss_test_support as support;
use wasmtime::{
    Store,
    component::{Component, Linker},
};

fn build_math_component(optimize_config: Option<OptimizeConfig>) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let wit_path = dir.path().join("math.wit");
    std::fs::write(
        &wit_path,
        "package demo:math@0.1.0;\nworld api {\n  export add: func(a: s64, b: s64) -> s64;\n}\n",
    )
    .unwrap();
    let src_path = dir.path().join("math.sus");
    std::fs::write(&src_path, "(ns demo.math)\n(defn add [a b] (+ a b))\n").unwrap();
    compile_file_with_options(
        &src_path,
        &wit_path,
        Some("api"),
        &[],
        &AotOptions {
            exports: vec![("add".into(), Symbol::namespaced("demo.math", "add"))],
            optimize: optimize_config.is_some(),
            optimize_config,
            ..Default::default()
        },
    )
    .unwrap()
}

fn invoke_add(bytes: &[u8], a: i64, b: i64) -> i64 {
    let engine = support::engine();
    let component = Component::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let linker = Linker::new(&engine);
    let instance = linker.instantiate(&mut store, &component).unwrap();
    let func = instance
        .get_typed_func::<(i64, i64), (i64,)>(&mut store, "add")
        .unwrap();
    func.call(&mut store, (a, b)).unwrap().0
}

#[test]
fn optimize_component_rejects_closed_world_and_non_components() {
    let error = optimize_component(b"\0asm\x01\0\0\0", OptimizeConfig::default()).unwrap_err();
    assert!(error.contains("Expected a WebAssembly component"), "{error}");
    let err = optimize_component(
        b"\0asm\x0d\0\x01\0",
        OptimizeConfig {
            level: OptLevel::O3,
            closed_world: true,
            merge_sources: false,
        },
    )
    .unwrap_err();
    assert!(err.contains("--closed-world"), "unexpected error: {err}");
}

#[test]
#[ignore = "requires Binaryen 133 or later; run with --include-ignored"]
fn compile_optimize_levels_closed_world_and_run_optimize_execute_cleanly() {
    let unoptimized = build_math_component(None);
    assert_eq!(invoke_add(&unoptimized, 40, 2), 42);

    let os_merged = build_math_component(Some(OptimizeConfig {
        level: OptLevel::Os,
        closed_world: false,
        merge_sources: false,
    }));
    assert!(
        os_merged.len() < unoptimized.len(),
        "expected Os component ({}) to be smaller than unoptimized ({})",
        os_merged.len(),
        unoptimized.len()
    );
    assert_eq!(invoke_add(&os_merged, 40, 2), 42);

    let cw_merged = build_math_component(Some(OptimizeConfig {
        level: OptLevel::O3,
        closed_world: true,
        merge_sources: false,
    }));
    assert_eq!(invoke_add(&cw_merged, 40, 2), 42);

    let run_opt = optimize_component(
        &unoptimized,
        OptimizeConfig {
            level: OptLevel::O2,
            closed_world: false,
            merge_sources: false,
        },
    )
    .unwrap();
    assert!(
        run_opt.len() < unoptimized.len(),
        "expected run-optimized component ({}) to be smaller than unoptimized ({})",
        run_opt.len(),
        unoptimized.len()
    );
    assert_eq!(invoke_add(&run_opt, 40, 2), 42);
}
