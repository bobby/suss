use super::*;

#[test]
fn run_grants_must_be_explicit_and_precede_guest_arguments() {
    let parse = |args: &[&str]| parse_command(lexopt::Parser::from_args(args.iter().copied()));
    for args in [
        &["run", "--dir", "a::/folder/../b", "app"][..],
        &["run", "--dir", "a::/dir", "--dir", "b::/dir", "app"],
        &["run", "--dir", "a::/dir", "--dir-rw", "b::/dir", "app"],
        &["run", "--dir-rw", "a::/../dir", "app"],
        &["run", "--dir", "a:://dir", "app"],
        &["run", "--env", "NAME=VALUE", "app"],
        &["run", "--env", "NAME", "--env", "NAME", "app"],
        &["run", "app", "--allow-loopback"],
    ] {
        assert!(parse(args).is_err(), "{args:?}");
    }
    let Command::Run { grants, args, .. } =
        parse(&["run", "app", "--", "--env", "SECRET", "--allow-loopback"]).unwrap()
    else {
        panic!("expected run")
    };
    assert!(grants.environment.is_empty() && !grants.loopback);
    assert_eq!(args, ["--env", "SECRET", "--allow-loopback"]);
}

fn budgets(args: &[&str]) -> (Option<u64>, Option<u64>) {
    match parse_command(lexopt::Parser::from_args(args.iter().copied())).unwrap() {
        Command::Repl { fuel, compile_fuel, .. } => (fuel, compile_fuel),
        command => panic!("expected REPL, got {command:?}"),
    }
}

#[test]
fn repl_fuel_defaults_and_legacy_aliases_are_unchanged() {
    for args in [&[][..], &["repl"][..], &["-r"][..]] {
        assert_eq!(budgets(args), (None, None));
    }
    for mode in ["repl", "-r"] {
        assert_eq!(budgets(&[mode, "--fuel", "21"]), (Some(21), None));
    }
}

#[test]
fn repl_compile_fuel_is_independent_of_flag_order() {
    for mode in ["repl", "-r"] {
        assert_eq!(budgets(&[mode, "--compile-fuel", "1"]), (None, Some(1)));
        assert_eq!(
            budgets(&[mode, "--fuel", "10000000", "--compile-fuel", "1"]),
            (Some(10_000_000), Some(1))
        );
        assert_eq!(
            budgets(&[mode, "--compile-fuel", "1", "--fuel", "10000000"]),
            (Some(10_000_000), Some(1))
        );
    }
}

#[test]
fn repl_repeated_budget_flags_only_replace_their_own_option() {
    assert_eq!(
        budgets(&[
            "repl",
            "--compile-fuel",
            "2",
            "--fuel",
            "7",
            "--compile-fuel",
            "3",
            "--fuel",
            "11"
        ]),
        (Some(11), Some(3))
    );
}

#[test]
fn repl_budget_values_reject_missing_invalid_negative_and_overflow() {
    for flag in ["--fuel", "--compile-fuel"] {
        assert!(parse_command(lexopt::Parser::from_args(["repl", flag])).is_err());
        for value in ["nope", "-1", "18446744073709551616"] {
            assert!(
                parse_command(lexopt::Parser::from_args(["repl", flag, value])).is_err(),
                "accepted {flag} {value}"
            );
        }
    }
    assert!(parse_command(lexopt::Parser::from_args(["repl", "--unknown"])).is_err());
}

#[test]
fn repl_budget_values_preserve_unsigned_boundaries() {
    assert_eq!(
        budgets(&[
            "repl",
            "--fuel",
            "0",
            "--compile-fuel",
            "18446744073709551615"
        ]),
        (Some(0), Some(u64::MAX))
    );
}
#[test]
fn eval_budget_options_are_scoped_to_the_expression() {
    let parse = |args: &[&str]| parse_command(lexopt::Parser::from_args(args.iter().copied()));
    let cmd = parse(&["--compile-fuel", "1", "-e", "-4", "--fuel", "20"]).unwrap();
    assert!(
        matches!(cmd, Command::Eval { expr, fuel: Some(20), compile_fuel: Some(1) } if expr == "-4")
    );
    assert!(matches!(
        parse(&["tests.cljc", "--compile-fuel", "30", "--fuel", "20"]).unwrap(),
        Command::RunFile {
            fuel: Some(20),
            compile_fuel: Some(30),
            ..
        }
    ));
    for args in [
        &["tests.cljc", "--fuel", "-1"][..],
        &["tests.cljc", "--compile-fuel"],
        &["--fuel", "1", "doctor"][..],
        &["-e", "1", "--fuel"],
        &["-e", "1", "--fuel", "-1"],
        &["-e", "1", "--bad"],
    ] {
        assert!(parse(args).is_err(), "{args:?}");
    }
}

fn aot_budget(args: &[&str]) -> Option<u64> {
    match parse_command(lexopt::Parser::from_args(args.iter().copied())).unwrap() {
        Command::CompileFile { compile_fuel, .. }
        | Command::CompileNamespace { compile_fuel, .. }
        | Command::CompileMain { compile_fuel, .. }
        | Command::CompileProject { compile_fuel, .. } => compile_fuel,
        other => panic!("expected compile command: {other:?}"),
    }
}
#[test]
fn aot_compile_fuel_defaults_and_all_modes_are_explicit() {
    for mode in [
        vec!["compile", "app.sus", "-w", "api.wit"],
        vec!["compile", "-n", "app", "-w", "api.wit"],
        vec!["compile", "app.sus", "-m", "app"],
        vec!["compile"],
    ] {
        assert_eq!(aot_budget(&mode), None);
        let mut configured = mode.clone();
        configured.extend(["--compile-fuel", "10000000000"]);
        assert_eq!(aot_budget(&configured), Some(10_000_000_000));
        let mut before = vec!["compile", "--compile-fuel", "10000000000"];
        before.extend_from_slice(&mode[1..]);
        assert_eq!(aot_budget(&before), Some(10_000_000_000));
    }
}
#[test]
fn aot_compile_fuel_rejects_invalid_values_and_preserves_u64_boundaries() {
    for value in ["-1", "no", "18446744073709551616"] {
        assert!(
            parse_command(lexopt::Parser::from_args([
                "compile",
                "--compile-fuel",
                value
            ]))
            .is_err()
        );
    }
    assert!(parse_command(lexopt::Parser::from_args(["compile", "--compile-fuel"])).is_err());
    assert_eq!(aot_budget(&["compile", "--compile-fuel", "0"]), Some(0));
    assert_eq!(
        aot_budget(&["compile", "--compile-fuel", "18446744073709551615"]),
        Some(u64::MAX)
    );
    assert_eq!(
        aot_budget(&["compile", "--compile-fuel", "1", "--compile-fuel", "2"]),
        Some(2)
    );
}

#[test]
fn optimize_flags_work_on_compile_and_run_and_reject_invalid_levels() {
    let parse = |args: &[&str]| parse_command(lexopt::Parser::from_args(args.iter().copied()));
    let Command::CompileProject { optimize, .. } = parse(&["compile"]).unwrap() else {
        panic!("expected project compile");
    };
    assert_eq!(optimize, None);

    let Command::CompileProject { optimize, .. } =
        parse(&["compile", "--opt-level", "Os", "--closed-world"]).unwrap()
    else {
        panic!("expected project compile");
    };
    assert_eq!(
        optimize,
        Some(Some(OptimizeConfig {
            level: OptLevel::Os,
            closed_world: true,
            merge_sources: false,
        }))
    );

    let Command::CompileProject { optimize, .. } = parse(&["compile", "--no-optimize"]).unwrap()
    else {
        panic!("expected project compile");
    };
    assert_eq!(optimize, Some(None));
    assert!(parse(&["compile", "--merge-sources", "--no-optimize"]).is_err());
    assert!(parse(&["compile", "--no-optimize", "--merge-sources"]).is_err());
    assert!(parse(&["compile", "--no-optimize", "-O", "--merge-sources"]).is_err());

    let Command::Run { optimize, .. } =
        parse(&["run", "-O", "--opt-level", "O2", "app.wasm"]).unwrap()
    else {
        panic!("expected run");
    };
    assert_eq!(
        optimize,
        Some(OptimizeConfig {
            level: OptLevel::O2,
            closed_world: false,
            merge_sources: false,
        })
    );

    assert!(parse(&["compile", "--opt-level", "O9"]).is_err());
    assert!(parse(&["run", "--opt-level", "O9", "app.wasm"]).is_err());
    assert!(parse(&["run", "--closed-world", "app.wasm"]).is_err());
    assert!(parse(&["run", "app.wasm", "--optimize"]).is_err());
}

#[test]
fn tree_shaking_applies_to_all_compilation_modes_and_normalizes_roots() {
    let parse = |args: &[&str]| parse_command(lexopt::Parser::from_args(args.iter().copied()));
    for mode in [
        &["app.sus", "-w", "api.wit"][..],
        &["-n", "app", "-w", "api.wit"],
        &["--main", "app"],
        &[],
    ] {
        let mut args = vec!["compile", "--keep-var", "lib/f", "--keep-ns", "other"];
        args.extend_from_slice(mode);
        args.extend(["--keep-var", "lib/f", "--tree-shake"]);
        let link = match parse(&args).unwrap() {
            Command::CompileFile { link, .. }
            | Command::CompileNamespace { link, .. }
            | Command::CompileMain { link, .. }
            | Command::CompileProject { link, .. } => link,
            _ => unreachable!(),
        };
        assert!(link.enabled());
        assert_eq!(link.keep_vars.len(), 1);
        assert!(link.keep_namespaces.contains("other"));
    }
    for invalid in [
        &["compile", "--no-tree-shake", "--tree-shake"][..],
        &["compile", "--keep-var", "lib/f", "--no-tree-shake"],
        &["compile", "--keep-var", "unqualified"],
        &["compile", "--keep-ns", "bad/ns"],
    ] {
        assert!(parse(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn help_directly_after_a_command_prints_help() {
    let parse = |args: &[&str]| parse_command(lexopt::Parser::from_args(args.iter().copied()));
    for command in ["compile", "check", "run", "test", "new", "deps", "repl", "nrepl", "watch", "dev", "wit", "cache", "doctor"] {
        for flag in ["--help", "-h"] {
            assert!(matches!(parse(&[command, flag]), Ok(Command::Help)), "{command} {flag}");
        }
    }
    // A component's own arguments stay its own.
    let Ok(Command::Run { args, .. }) = parse(&["run", "app.wasm", "--", "--help"]) else {
        panic!("expected run")
    };
    assert_eq!(args, ["--help"]);
}
