//! How much of a chunked lazy seq first, nth, reduce and concat realize,
//! against JVM Clojure, plus Suss's own chunk caching across GC.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use serde_json::{Value, json};
use suss_cli::{portable_macro_data::FormBridge, portable_session::Session};
use suss_reader::forms::{Form, Kind};

const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/chunk-effect.cljc");

// Decode actual canonical storage through the existing bounded FormBridge,
// without guest equality or printing. Unknown result kinds fail, never wildcard.
fn tagged(form: &Form) -> Value {
    assert!(form.metadata.is_empty(), "unexpected observation metadata");
    match &form.kind {
        Kind::Long(n) => json!(n),
        Kind::Vector(items) => Value::Array(items.iter().map(tagged).collect()),
        other => panic!("unsupported actual observation kind: {other:?}"),
    }
}
fn observe(session: &mut Session, bridge: &FormBridge, source: &str) -> Value {
    let value = session
        .eval(source)
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    session.collect().unwrap();
    tagged(&bridge.read(session, &value, 0..source.len()).unwrap())
}

/// Chunked seqs realize as much as JVM Clojure's in both phases (#597).
#[test]
fn chunk_effects_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        // The largest input is 65 items.
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/chunk-effect-cases.json"), Some(PRELUDE), &mut session);
    }
}

#[test]
fn chunk_demand_cache_and_retry_survive_gc_between_source_fragments() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(PRELUDE).unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        session.eval("(chunk-effect-reset) (def retained-chunks (chunk-effect-producer (chunk-effect-input 65)))").unwrap();
        session.collect().unwrap();
        assert_eq!(observe(&mut session, &bridge, "(first retained-chunks)"), json!(0));
        assert_eq!(observe(&mut session, &bridge, "(nth retained-chunks 31)"), json!(31));
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-attempts"), json!(1));
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-trace"), json!((0..32).collect::<Vec<_>>()));
        session.eval("(reset! chunk-effect-fail true)").unwrap();
        assert_eq!(
            observe(&mut session, &bridge, "(try (nth retained-chunks 32) (catch :default e (:x (ex-data e))))"),
            json!(32)
        );
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-attempts"), json!(2));
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-trace"), json!((0..33).collect::<Vec<_>>()));
        session.eval("(reset! chunk-effect-fail false)").unwrap();
        session.collect().unwrap();
        assert_eq!(observe(&mut session, &bridge, "(nth retained-chunks 32)"), json!(32));
        assert_eq!(observe(&mut session, &bridge, "(nth retained-chunks 33)"), json!(33));
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-attempts"), json!(3));
        let expected: Vec<_> = (0..32).chain([32]).chain(32..64).collect();
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-trace"), json!(expected));
        // Earlier chunk remains cached after failed and successful tail attempts.
        assert_eq!(observe(&mut session, &bridge, "(nth retained-chunks 31)"), json!(31));
        assert_eq!(observe(&mut session, &bridge, "@chunk-effect-attempts"), json!(3));
    }
}
