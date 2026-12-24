//! Reducible control flow compiles to block, loop and br without the
//! block-index dispatcher (#358).
use suss_compile::portable::{
    self,
    resolve::{Environment, Phase},
};

/// Physical local numbers now depend on live ranges. Recognize the dispatch
/// loop itself: the PC is initialized to zero, then tested against state 0.
fn functions(source: &str) -> Vec<(usize, bool)> {
    use wasmparser::{Operator::*, Parser, Payload};
    let wasm = portable::compile_in(source, &Environment::default(), Phase::Runtime).unwrap();
    let mut found = Vec::new();
    for payload in Parser::new(0).parse_all(&wasm) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else { continue; };
        let ops = body.get_operators_reader().unwrap().into_iter()
            .collect::<Result<Vec<_>, _>>().unwrap();
        let loops = ops.iter().filter(|op| matches!(op, Loop { .. })).count();
        let dispatch = ops.windows(7).any(|ops| matches!(ops, [
            I32Const { value: 0 }, LocalSet { local_index: pc }, Loop { .. },
            LocalGet { local_index: read }, I32Const { value: 0 }, I32Eq, If { .. }
        ] if pc == read));
        found.push((loops, dispatch));
    }
    found
}

#[test]
fn loops_and_ifs_compile_without_block_dispatch() {
    for source in [
        "(fn [x] x)",
        "(fn [n g] (loop [i 0 c 0] (if (< i n) (recur (inc i) (g i)) c)))",
        "(fn [x] (if x (if (nil? x) 1 2) (let [y (if (identical? x 3) 4 5)] y)))",
        "(fn [n] (loop [i 0] (if (< i n) (recur (loop [j i] (if (< j 3) (recur (inc j)) (inc j)))) i)))",
    ] {
        let functions = functions(source);
        assert!(functions.iter().all(|(_, touched)| !touched), "{source} dispatches: {functions:?}");
    }
    let loops = |source| functions(source).iter().map(|(loops, _)| loops).sum::<usize>();
    assert_eq!(loops("(fn [n g] (loop [i 0 c 0] (if (< i n) (recur (inc i) (g i)) c)))"), 1);
    assert_eq!(loops("(fn [x] (if x 1 2))"), 0);
}
