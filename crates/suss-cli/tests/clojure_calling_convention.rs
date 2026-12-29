//! ADR-0004's calling convention (#353) against JVM Clojure 1.12.6: typed
//! entries, the spread entry, variadic adapters, the out-of-line path for
//! callables that aren't closures, and Clojure's arity errors. Expected strings
//! are JVM Clojure's, run with each case's definitions (as `defn`s and
//! `declare`; here `def` of a named `fn`, which compiled macros aren't needed
//! for), except where noted:
//! JVM Clojure names an anonymous function after its generated class
//! (`user/eval172/fn--173`), where Suss reports `fn`, so those cases compare
//! the message up to the name.
use suss_compile::portable_session::gc::*;
use suss_cli::portable_session::Session;

fn units(session: &mut Session, value: &suss_cli::portable_session::SessionValue) -> String {
    let units = session
        .inspect(value, |mut store, value| {
            let array = value.unwrap_anyref().unwrap().rooted_array(&mut store)?.unwrap();
            Ok(array
                .elems(&mut store)?
                .map(|unit| unit.unwrap_i32() as u16)
                .collect::<Vec<_>>())
        })
        .unwrap();
    String::from_utf16(&units).unwrap()
}
const DEFINITIONS: &[&str] = &[
    "(def f (fn f [x] x))",
    "(def g (fn g [a b & r] [a b r]))",
    "(def h (fn h ([a] 1) ([a b c] 3)))",
    "(def wide (fn wide [a b c d e f g h i j] [a j]))",
    "(def wide-v (fn wide-v [a b c d e f g h i & more] [i more]))",
    "(def nine (fn nine [a b c d e f g h i] i))",
    "(def fact (fn fact [n] (if (zero? n) 1 (* n (fact (dec n))))))",
    "(defprotocol P (m [this] [this a]))",
    "(extend-type nil P (m ([this] :one)))",
    "(deftype Inv [] IFn (-invoke [_ x] [:inv x]))",
];
fn sessions() -> [Session; 2] {
    [Session::new_repl().unwrap(), Session::new_macro().unwrap()].map(|mut session| {
        for definition in DEFINITIONS {
            session.eval(definition).unwrap_or_else(|error| panic!("{definition}: {error}"));
        }
        session
    })
}
/// `source`'s printed value, or `[:error message]`, the same in both phases.
fn outcome(sessions: &mut [Session; 2], source: &str) -> String {
    let [first, second] = sessions.each_mut().map(|session| {
        let value = session
            .eval(&format!(
                "(pr-str (try {source} (catch :default error [:error (ex-message error)])))"
            ))
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        units(session, &value)
    });
    assert_eq!(first, second, "{source}");
    first
}
fn check(cases: &[(&str, &str)]) {
    let mut sessions = sessions();
    for (source, expected) in cases {
        assert_eq!(outcome(&mut sessions, source), *expected, "{source}");
    }
}

#[test]
fn arity_errors_are_clojures_for_every_entry() {
    check(&[
        // A missing fixed arity's entry, a variadic minimum, multiple arities.
        ("(f 1 2)", r#"[:error "Wrong number of args (2) passed to: user/f"]"#),
        ("(f)", r#"[:error "Wrong number of args (0) passed to: user/f"]"#),
        ("(g 1)", r#"[:error "Wrong number of args (1) passed to: user/g"]"#),
        ("(h 1 2)", r#"[:error "Wrong number of args (2) passed to: user/h"]"#),
        // Through the spread entry.
        ("(apply f [1 2])", r#"[:error "Wrong number of args (2) passed to: user/f"]"#),
        ("(nine 1 2 3 4 5 6 7 8)", r#"[:error "Wrong number of args (8) passed to: user/nine"]"#),
        // A core function.
        ("(map)", r#"[:error "Wrong number of args (0) passed to: clojure.core/map"]"#),
    ]);
    let mut sessions = sessions();
    // A known closure called with another count, and a native protocol
    // implementation called with an arity it lacks: JVM Clojure names these
    // `user/evalN/fn--M`.
    for (source, count) in [("((fn [a b] [a b]) 1)", 1), ("(m nil 1)", 2)] {
        let outcome = outcome(&mut sessions, source);
        assert_eq!(outcome, format!(r#"[:error "Wrong number of args ({count}) passed to: fn"]"#), "{source}");
    }
}

#[test]
fn entries_adapters_and_spread_take_every_argument_count() {
    check(&[
        ("(g 1 2)", "[1 2 nil]"),
        ("(g 1 2 3 4)", "[1 2 (3 4)]"),
        ("(h 1 2 3)", "3"),
        ("(apply f [1])", "1"),
        ("(take 3 (apply (fn [& xs] xs) (range)))", "(0 1 2)"),
        ("(apply g 1 2 (range 3))", "[1 2 (0 1 2)]"),
        ("(apply + 1 2 [3 4])", "10"),
        // More than eight arguments: the spread entry.
        ("(wide 1 2 3 4 5 6 7 8 9 10)", "[1 10]"),
        ("(wide-v 1 2 3 4 5 6 7 8 9 10 11)", "[9 (10 11)]"),
        ("(wide-v 1 2 3 4 5 6 7 8 9)", "[9 nil]"),
        ("(nine 1 2 3 4 5 6 7 8 9)", "9"),
        ("(apply wide (range 10))", "[0 9]"),
        ("(apply nine (range 9))", "8"),
        // Known callees: a local fn, a named fn's self reference, recursion.
        ("(let [k (fn [x] (* 2 x))] (k 21))", "42"),
        ("((fn self [n] (if (pos? n) (self (dec n)) :done)) 10000)", ":done"),
        ("(fact 20)", "2432902008176640000"),
        ("(map (fn [x y] (+ x y)) [1 2] [3 4])", "(4 6)"),
        ("(reduce (fn [a b] (+ a b)) (range 5))", "10"),
    ]);
}

#[test]
fn values_that_arent_closures_are_called_out_of_line() {
    check(&[
        ("(:a {:a 1})", "1"),
        ("(:b {:a 1} :d)", ":d"),
        ("({:a 1} :a)", "1"),
        ("({:a 1} :b 2)", "2"),
        ("([4 5 6] 1)", "5"),
        ("(#{1 2} 2)", "2"),
        ("(#{1 2} 3)", "nil"),
        ("((Inv.) 5)", "[:inv 5]"),
        ("(apply (Inv.) [6])", "[:inv 6]"),
        ("(m nil)", ":one"),
        // The genuine Unbound callable identifies its actual Var, as Clojure does.
        ("(do (def u) (u))", r#"[:error "Attempting to call unbound fn: #'user/u"]"#),
        // JVM Clojure throws ClassCastException (NullPointerException for
        // nil), naming JVM classes; Suss's message is its own.
        ("(1 2)", r#"[:error "Not callable: java.lang.Long"]"#),
        ("(nil 1)", r#"[:error "Not callable: nil"]"#),
        (r#"("s" 1)"#, r#"[:error "Not callable: java.lang.String"]"#),
    ]);
}

/// Sites remember what they last admitted or tested (#801). One site here
/// sees a callee or class change between uses, and a rejected callee still
/// fails before its arguments run.
#[test]
fn cached_sites_follow_each_callee_and_class() {
    check(&[
        // A number fails the IFn cast before the argument's effect; nil passes
        // the cast and fails at invocation, after it.
        ("(let [a (atom 0) call (fn [c] (try (c (swap! a inc)) (catch :default _ :thrown)))]
            [(call identity) (call 5) (call identity) (call nil) (call :k) (call identity)
             (call \"s\") (call nil) (call {4 :four 8 :eight}) (call 5) (call identity) @a])",
         "[1 :thrown 2 :thrown nil 5 :thrown :thrown nil :thrown 8 8]"),
        // A Var's callee is read at each call.
        ("(do (def cf inc) (def via (fn [x] (cf x)))
              [(via 1) (do (def cf 7) (try (via 1) (catch :default _ :thrown)))
               (do (def cf dec) (via 1)) (do (def cf (Inv.)) (via 1)) (do (def cf inc) (via 1))])",
         "[2 :thrown 0 [:inv 1] 2]"),
        ("(let [a (atom []) call (fn [c] (try (c (swap! a conj :arg)) (catch :default e (ex-message e))))]
            [(call 1) @a (call nil) @a])",
         r#"["Not callable: java.lang.Long" [] "Not callable: nil" [:arg]]"#),
        ("(let [t (fn [c x] (instance? c x))]
            [(t Long 1) (t Long \"a\") (t String \"a\") (t String 1) (t Long 1) (t Long 4611686018427387904)
             (t Number 1.5) (t Number 1) (t Number nil) (t Inv (Inv.)) (t Inv 1) (t Inv nil) (t Inv :k)
             (t Inv (ex-info \"e\" {})) (t Long (Inv.)) (t Inv (Inv.)) (t Inv [])])",
         "[true false true false true true true true false true false false false false false true false]"),
        ("(let [t (fn [c x] (instance? c x)) e (ex-info \"e\" {})]
            [(t Exception e) (t Exception 1) (t Throwable e)
             (t Exception (Inv.)) (t Inv e) (t Exception e)])",
         "[true false true false false true]"),
        ("(do (deftype Q [a]) (def q? (fn [c x] (instance? c x)))
              (let [old (Q. 1) before Q]
                [(q? Q old) (q? Q 1) (do (deftype Q [a]) [(q? before old) (q? Q old) (q? Q (Q. 2)) (q? before (Q. 2))])]))",
         "[true false [true false true false]]"),
        // One protocol call site serves more receiver types than it caches,
        // and follows a method replaced for a type it has cached. Both
        // replaced methods come from extend-type: JVM Clojure refuses to
        // extend a protocol to a deftype that implements it inline.
        ("(do (defprotocol Shape (area [s]))
              (deftype Sq [n])
              (deftype Ci [n] Shape (area [_] [:ci n]))
              (deftype Tr [n] Shape (area [_] [:tr n]))
              (deftype Pe [n] Shape (area [_] [:pe n]))
              (deftype He [n] Shape (area [_] [:he n]))
              (extend-type Long Shape (area [n] [:long n]))
              (extend-type Sq Shape (area [s] [:sq (.-n s)]))
              (def area-of (fn [s] (area s)))
              (let [all (fn [] (mapv area-of [(Sq. 1) (Ci. 2) 3 (Tr. 0) (Pe. 1) (He. 2) (Sq. 4) (Ci. 5) (Sq. 6) 7 (Ci. 8)]))
                    before (all)]
                (extend-type Long Shape (area [n] [:long2 n]))
                (extend-type Sq Shape (area [s] [:sq2 (.-n s)]))
                [before (all) (try (area-of :k) (catch :default _ :thrown)) (area-of (Sq. 9))]))",
         "[[[:sq 1] [:ci 2] [:long 3] [:tr 0] [:pe 1] [:he 2] [:sq 4] [:ci 5] [:sq 6] [:long 7] [:ci 8]] [[:sq2 1] [:ci 2] [:long2 3] [:tr 0] [:pe 1] [:he 2] [:sq2 4] [:ci 5] [:sq2 6] [:long2 7] [:ci 8]] :thrown [:sq2 9]]"),
        // A warm site: Exception and Throwable admit an ExceptionInfo, whose
        // descriptor is its own, on every test and at every catch.
        ("(do (def th? (fn [x] (instance? Throwable x))) (def ex? (fn [x] (instance? Exception x)))
              (def inv? (fn [x] (instance? Inv x)))
              [(mapv th? [(ex-info \"a\" {}) (ex-info \"b\" {}) 1 (Exception. \"c\") (ex-info \"d\" {}) (Inv.) nil])
               (mapv ex? [(Exception. \"c\") (ex-info \"a\" {}) (Inv.) (ex-info \"b\" {}) \"s\"])
               (mapv inv? [(Inv.) (ex-info \"a\" {}) (Inv.) 1 (Exception. \"c\") (Inv.)])
               (mapv (fn [i] (try (try (throw (ex-info \"boom\" {:i i})) (catch Exception e [:caught (:i (ex-data e))]))
                                  (catch :default e [:escaped i]))) [1 2 3])])",
         "[[true true false true true false false] [true true false true false] [true false true false false true] [[:caught 1] [:caught 2] [:caught 3]]]"),
        // A site forgets the descriptor it refused when its class changes.
        ("(do (deftype Pa []) (deftype Pb []) (def is? (fn [c x] (instance? c x)))
              (let [a (Pa.) b (Pb.)]
                [(is? Pa a) (is? Pa b) (is? Pa b) (is? Pb b) (is? Pb a) (is? Pb a) (is? Pa a) (is? Pa b)
                 (is? Exception b) (is? Exception (ex-info \"x\" {})) (is? Exception b) (is? Pb b)]))",
         "[true false false true false false true false false true false true]"),
        // A small integer is cast inline; any other operand takes the cast.
        ("[(even? 2) (even? 3) (even? -4) (even? 4611686018427387904) (odd? -1) (odd? 9223372036854775807)
           (try (even? 1.5) (catch :default _ :thrown)) (try (even? nil) (catch :default _ :thrown))
           (long 3) (long 3.7) (long -3.7) (unchecked-long 5) (unchecked-long 5.9) (even? 10N)]",
         "[true false true true true true :thrown :thrown 3 3 -3 5 5 true]"),
        // A throw leaves through the handlers of the function it is in.
        ("(let [log (atom [])]
            [(try (throw (ex-info \"a\" {:n 1})) (catch :default e (:n (ex-data e))) (finally (swap! log conj :f)))
             (try (try (throw (ex-info \"b\" {:n 2})) (finally (swap! log conj :g))) (catch :default e (:n (ex-data e))))
             @log])",
         "[1 2 [:f :g]]"),
    ]);
}
