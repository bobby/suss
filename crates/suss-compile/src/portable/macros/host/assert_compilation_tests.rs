use super::*;

#[test]
fn assert_flag_is_read_in_the_macro_store_before_operand_analysis() {
    for mut target in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        let mut macros = MacroHost::new().unwrap();
        let initial = macros.session.eval("suss.core/*assert*").unwrap();
        assert!(matches!(macros.bridge.read(&mut macros.session, &initial, 0..0).unwrap().kind, Kind::Bool(true)));
        macros.session.eval("(alter-var-root #'suss.core/*assert* (constantly false))").unwrap();
        macros.session.collect().unwrap();
        let source = "(assert definitely-missing (also-missing))";
        let omitted = target.eval_with_macros(source, &mut macros).unwrap();
        let mut bridge = FormBridge::new(&mut target).unwrap();
        assert!(matches!(bridge.read(&mut target, &omitted, 0..source.len()).unwrap().kind, Kind::Nil));
        // A disabled macro still has its real compiled arities. Omitting
        // analysis is not a host-side blanket skip of assert forms.
        for source in ["(assert)", "(assert true 1 2)"] {
            assert!(matches!(target.eval_with_macros(source, &mut macros),
                Err(SessionError::Compile(_))), "{source}");
        }
        let repeated_source = "(try (assert false) (catch :default e (ex-message e)))";
        let disabled_known = target.eval_with_macros(repeated_source, &mut macros).unwrap();
        assert!(matches!(bridge.read(&mut target, &disabled_known, 0..0).unwrap().kind, Kind::Nil));
        // Function conditions expand to the same macro.
        let conditions = "((fn [x] {:pre [false] :post [false]} x) nil)";
        let omitted = target.eval_with_macros(conditions, &mut macros).unwrap();
        assert!(matches!(bridge.read(&mut target, &omitted, 0..0).unwrap().kind, Kind::Nil));
        macros.session.eval("(alter-var-root #'suss.core/*assert* (constantly true))").unwrap();
        macros.session.collect().unwrap();
        // Recompile identical text after the flag changes. Expansion must
        // observe current Macro state rather than replaying a cached result.
        let problem = target.eval_with_macros(repeated_source, &mut macros).unwrap();
        let observed = bridge.read(&mut target, &problem, 0..0).unwrap();
        assert!(matches!(observed.kind, Kind::String(ref units)
            if String::from_utf16(units).unwrap() == "Assert failed: false"));
    }
}
