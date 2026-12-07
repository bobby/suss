//! Public transducers, array initializers and lazy-seq resolution through
//! compiled source macros.
#[path = "../../suss-compile/tests/support/portable_decode.rs"]
mod portable_decode;
#[path = "support/jvm_oracle.rs"]
mod jvm_oracle;
use portable_decode::{Decoder, Observation};
use suss_cli::{portable_macros::CompiledMacros, portable_session::Session};

/// Transducers, eductions, completing, constantly and the array initializers
/// match JVM Clojure, values and ordered effects, in both phases after GC (#597).
#[test]
fn public_transducers_and_array_initializers_match_jvm_clojure_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/transducer-cases.json"),
            None,
            &mut session,
        );
        jvm_oracle::assert_matches_jvm(
            include_str!("../../../tests/oracle/array-initializer-cases.json"),
            None,
            &mut session,
        );
    }
}

#[test]
fn public_lazy_seq_respects_core_resolution_aliases_exclusions_and_shadows() {
    use suss_cli::portable_session::SessionError;
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = CompiledMacros::new().unwrap();
        for (source, expected) in [
            ("(first (lazy-seq (list 17)))", 17_i64),
            ("(first (cljs.core/lazy-seq (list 23)))", 23),
            (
                "(ns lazy.alias (:require [cljs.core :as c])) (first (c/lazy-seq (list 29)))",
                29,
            ),
            (
                "(ns lazy.renamed (:refer-clojure :rename {lazy-seq delayed})) (first (delayed (list 31)))",
                31,
            ),
            (
                "(ns lazy.lexical) (let [lazy-seq (fn [x] x)] (lazy-seq 37))",
                37,
            ),
            (
                "(ns lazy.owned) (def lazy-seq (fn [x] x)) (lazy-seq 41)",
                41,
            ),
        ] {
            let result = session
                .eval_with_macros(source, &mut macros)
                .unwrap_or_else(|error| {
                    panic!(
                        "{source}: {}",
                        suss_cli::portable_repl::error_display(&mut session, &error)
                    )
                });
            session.collect().unwrap();
            assert_eq!(
                Decoder::new(16)
                    .decode_session(&mut session, &result)
                    .unwrap(),
                Observation::Long(expected),
                "{source}"
            );
        }
        let error = session
            .eval_with_macros(
                "(ns lazy.value (:refer-clojure :rename {lazy-seq delayed})) delayed",
                &mut macros,
            )
            .unwrap_err();
        let SessionError::Compile(diagnostic) = error else {
            panic!("Macro rename must not synthesize an ordinary value")
        };
        assert!(
            diagnostic.message.contains("delayed") && diagnostic.message.contains("Unresolved"),
            "{}",
            diagnostic.message
        );
        let error = session
            .eval_with_macros(
                "(ns lazy.excluded (:refer-clojure :exclude [lazy-seq])) (lazy-seq (list 1))",
                &mut macros,
            )
            .unwrap_err();
        let SessionError::Compile(diagnostic) = error else {
            panic!("Expected unresolved macro diagnostic")
        };
        assert!(
            diagnostic.message.contains("lazy-seq") && diagnostic.message.contains("Unresolved"),
            "{}",
            diagnostic.message
        );
        let qualified=session.eval_with_macros("(ns lazy.excluded (:refer-clojure :exclude [lazy-seq])) (first (cljs.core/lazy-seq (list 47)))",&mut macros).unwrap();
        session.collect().unwrap();
        assert_eq!(
            Decoder::new(16)
                .decode_session(&mut session, &qualified)
                .unwrap(),
            Observation::Long(47)
        );
        let result = session
            .eval_with_macros(
                "(ns lazy.recovery) (first (lazy-seq (list 43)))",
                &mut macros,
            )
            .unwrap();
        session.collect().unwrap();
        assert_eq!(
            Decoder::new(16)
                .decode_session(&mut session, &result)
                .unwrap(),
            Observation::Long(43)
        );
    }
}
