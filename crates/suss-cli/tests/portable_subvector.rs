//! Subvectors against JVM Clojure, including bounds errors, plus Suss's own
//! sharing of the backing vector across GC.
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use suss_cli::portable_session::Session;
const PRELUDE: &str = include_str!("../../../tests/oracle/preludes/subvector.cljc");
// Probes also inspect subvector sharing through fields private to suss.core;
// these core-internal checks use the host's privileged evaluation.
fn truth(session: &mut Session, source: &str) {
    let value = session.eval_privileged(source).unwrap();
    let raw = session
        .inspect(&value, |mut store, value| {
            Ok(suss_cli::portable_session::sentinel_tag(&mut store, &value)?.unwrap())
        })
        .unwrap();
    assert_eq!(raw, 4, "{source}");
}
/// Subvectors behave as JVM Clojure's in both phases, and a bounds error
/// leaves the session usable (#597).
#[test]
fn public_subvectors_match_jvm_clojure_in_both_phases_after_gc() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        jvm_oracle::assert_matches_jvm(include_str!("../../../tests/oracle/subvector-cases.json"), Some(PRELUDE), &mut session);
    }
}
#[test]
fn subvector_retains_actual_backing_and_rooted_contents_across_gc() {
    use suss_cli::portable_macro_data::FormBridge;
    use suss_reader::forms::Kind;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        session.set_operation_fuel(100_000_000);
        session.eval(PRELUDE).unwrap();
        let bridge = FormBridge::new(&mut session).unwrap();
        let original = session.eval("sv-view").unwrap();
        let project = session.eval("(fn [v] (into [] v))").unwrap();
        truth(
            &mut session,
            "(and (identical? (.-v sv-view) sv-base) (identical? (.-v sv-nested) sv-base) (= (.-start sv-nested) 31) (= (.-end sv-nested) 34) (identical? (.-v (pop sv-view)) sv-base) (identical? (.-v (with-meta sv-view {:x 1})) sv-base))",
        );
        session
            .eval("(def sv-updated (assoc sv-view 1 99)) (def sv-extended (conj sv-view 99))")
            .unwrap();
        session.collect().unwrap();
        truth(
            &mut session,
            "(and (not (identical? (.-v sv-updated) sv-base)) (not (identical? (.-v sv-extended) sv-base)) (= (nth sv-base 32) 32) (= (nth sv-base 64) 64) (identical? (suss.core/pv-aget (.-root (.-v sv-updated)) 0) (suss.core/pv-aget (.-root sv-base) 0)))",
        );
        session.eval("(set! sv-view nil) (set! sv-nested nil) (set! sv-parent nil) (set! sv-base nil) (set! sv-updated nil) (set! sv-extended nil)").unwrap();
        session.collect().unwrap();
        let projected = session.invoke(&project, &[&original]).unwrap();
        let form = bridge.read(&mut session, &projected, 0..0).unwrap();
        let Kind::Vector(items) = form.into_parts().2 else {
            panic!("canonical projected vector")
        };
        assert_eq!(items.len(), 33);
        for (i, item) in items.iter().enumerate() {
            assert!(
                matches!(&item.kind, Kind::Long(n) if *n == (i + 31) as i64)
            );
        }
    }
}
