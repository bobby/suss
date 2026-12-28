//! Suss CLI - Command-line interface for the Suss language
//!
//! Uses WASM compilation + wasmtime for all expression evaluation.

mod args;
mod build_tasks;
mod test_runner;
mod compatibility;
mod editor;
mod nrepl;
mod repl_sources;
mod project;
use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
mod browser;
mod component;
#[cfg(unix)]
mod terminal_input;
#[cfg(unix)]
mod session_event_loop;
#[cfg(unix)]
mod native_repl_host;

#[cfg(not(unix))]
use rustyline::{error::ReadlineError, DefaultEditor};

fn main() {
    match args::parse_args() {
        Ok((flags, cmd)) => match flags.expansion_fuel {
            Some(fuel) if !matches!(cmd, args::Command::Repl { .. }) => {
                suss_compile::portable::expansion::Expansion::limited(fuel)
                    .run(|| run_command(flags, cmd));
            }
            _ => run_command(flags, cmd),
        },
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

use suss_compile::{build_cache, portable::aot::LinkOptions};

/// Select the build directory by the documented precedence. Project
/// compilation calls this again once deps.sus supplies `:build-dir`.
fn configure_cache(
    flags: &args::GlobalFlags,
    project_build_dir: Option<std::path::PathBuf>,
    start: &std::path::Path,
) {
    let flag = if flags.no_cache {
        Some(build_cache::Settings::Disabled)
    } else {
        flags
            .build_dir
            .as_ref()
            .map(|directory| build_cache::Settings::Directory(directory.into()))
    };
    build_cache::configure(build_cache::cli_settings(flag, project_build_dir, start));
}

#[cfg(not(target_family = "wasm"))]
fn core_policy() -> Result<Option<bool>, String> {
    match std::env::var("SUSS_AOT_CORE").as_deref() {
        Ok("full") => Ok(Some(false)),
        Ok("pruned") => Ok(Some(true)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        _ => Err("SUSS_AOT_CORE must be full or pruned".into()),
    }
}

/// The semantic request of a compile, for whole-build reuse: every argument
/// that can change its outputs, plus the directory relative paths resolve in.
fn compile_request(fields: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let mut request = vec![(
        "cwd",
        std::env::current_dir()
            .map(|directory| directory.display().to_string())
            .unwrap_or_default(),
    )];
    request.extend(fields.iter().cloned());
    request
}

fn cache_command(action: args::CacheAction) {
    let Some(directory) = build_cache::current() else {
        println!("Build cache disabled");
        return;
    };
    match action {
        args::CacheAction::Info => {
            println!("Build directory: {}", directory.root().display());
            println!("Cached bytes: {}", directory.size());
        }
        args::CacheAction::Clean => match directory.clean() {
            Ok(removed) => println!(
                "Removed {removed} cached bytes from {}",
                directory.root().display()
            ),
            Err(error) => {
                eprintln!("Error: {error}");
                std::process::exit(1);
            }
        },
    }
}

fn run_command(mut flags: args::GlobalFlags, mut cmd: args::Command) {
    let report = match &cmd {
        args::Command::CompileFile { link, .. }
        | args::Command::CompileNamespace { link, .. }
        | args::Command::CompileProject { link, .. }
        | args::Command::CompileMain { link, .. } => link.report.clone(),
        _ => None,
    };
    // A cached final artifact does not contain a linker trace.
    flags.no_cache |= report.is_some();
    if !matches!(cmd, args::Command::CompileProject { .. }) {
        configure_cache(&flags, None, std::path::Path::new("."));
    }
    // These commands also report analysis and tool failures from preparation.
    let context = match cmd {
        args::Command::Lint { .. } | args::Command::Analyze { .. } => "Error",
        _ => "Error loading config",
    };
    let (paths, resolution, repl_basis) = project::prepare(&flags, &mut cmd).unwrap_or_else(|e| {
        eprintln!("{context}: {e}");
        std::process::exit(1)
    });
    match cmd {
        args::Command::New { .. } | args::Command::Import { .. } | args::Command::Compatibility(_) | args::Command::Migrate { .. } | args::Command::Basis { .. } | args::Command::Deps(_) => (),
        args::Command::MainMode(_) | args::Command::ExecMode(_) => unreachable!("resolved during project preparation"),
        args::Command::Invoke(source) => {
            if let Err(error) = run_eval_compiled(paths, &source, None, None, None, false, None) {
                eprintln!("Error: {error}");
                std::process::exit(1);
            }
        }
        args::Command::Test(request) => {
            let code = test_runner::run(request, paths).unwrap_or_else(|e| {
                eprintln!("Test error: {e}");
                1
            });
            std::process::exit(code)
        }
        args::Command::Doctor => {
            if let Err(error) = component::doctor::check() {
                eprintln!("Host check failed: {error:#}");
                std::process::exit(1);
            }
        }
        args::Command::Nrepl { port } => {
            if let Err(error) = nrepl::serve(repl_basis.expect("resolved nREPL basis"), port) {
                eprintln!("nREPL: {error}");
                std::process::exit(1);
            }
        }
        args::Command::Repl { fuel, compile_fuel } => {
            #[cfg(unix)]
            run_repl(paths, fuel, compile_fuel, flags.expansion_fuel, repl_basis, flags.locked);
            #[cfg(not(unix))]
            {
                let _ = repl_basis;
                run_repl(paths, fuel, compile_fuel, flags.expansion_fuel);
            }
        }
        args::Command::Eval { expr, fuel, compile_fuel } => {
            run_eval(paths, &expr, fuel, compile_fuel);
        }
        args::Command::RunFile { path, argv, fuel, compile_fuel } => {
            run_file(paths, &path, argv.as_deref(), fuel, compile_fuel);
        }
        args::Command::CompileFile { link, browser, source, world_wit, wit_world, src_paths: _, exports, imports, output, optimize, compile_fuel } => {
            compile_source(&link, &resolution, browser, Some(&source), None, &world_wit, wit_world.as_deref(), &paths, &exports, &imports, &output, optimize, compile_fuel);
        }
        args::Command::Main { namespace, args } => {
            let wasm = build_main(&resolution, None, &namespace, &paths, None, &LinkOptions::default());
            component::run_main(&namespace, &wasm, &args);
        }
        args::Command::CompileMain {
            link,
            source,
            namespace,
            src_paths: _,
            output,
            optimize,
            compile_fuel,
        } => {
            if optimize.is_some() {
                eprintln!("Compilation error: --optimize doesn't support --main command components yet");
                std::process::exit(1);
            }
            let wasm = build_main(&resolution, source.as_deref(), &namespace, &paths, compile_fuel, &link);
            if let Err(e) = build_cache::write_output(std::path::Path::new(&output), &wasm) {
                eprintln!("Error writing output file '{output}': {e}");
                std::process::exit(1);
            }
            println!("Compiled {} -> {output} ({} bytes)", source.as_ref().unwrap_or(&namespace), wasm.len());
            println!("Run with: suss run {output}");
        }
        args::Command::CompileNamespace { link, browser, namespace, src_paths: _, world_wit, wit_world, exports, imports, output, optimize, compile_fuel } => {
            compile_source(&link, &resolution, browser, None, Some(&namespace), &world_wit, wit_world.as_deref(), &paths, &exports, &imports, &output, optimize, compile_fuel);
        }
        args::Command::CompileProject { link, build, browser, world, config_path, optimize, compile_fuel, check } => {
            compile_project(&link, browser, &flags, build.as_deref(), world.as_deref(), config_path.as_deref(), optimize, compile_fuel, check);
        }
        args::Command::Cache { action } => cache_command(action),
        args::Command::Lint { .. } | args::Command::Analyze { index: Some(_), .. } => (),
        args::Command::Analyze { index: None, imports, world: _, file, namespace, src_paths: _, emit, pretty, compile_fuel } => {
            analyze_command(&imports, file.as_deref(), namespace.as_deref(), &paths, emit, pretty, compile_fuel);
        }
        args::Command::Run { build, component_path, invoke, command_mode, args, grants, http, optimize } => {
            let graph = build.as_deref().map(|name| project::runtime_graph(&flags, name)).transpose().unwrap_or_else(|e| {
                eprintln!("Error loading runtime providers: {e}");
                std::process::exit(1)
            });
            component::run(graph, &component_path, &invoke, command_mode, &args, &grants, http.as_ref(), optimize);
        }
        args::Command::Help => args::print_help(),
        args::Command::Version => println!("suss {}", env!("CARGO_PKG_VERSION")),
    }
    if let Some(report) = report {
        eprintln!("{}", serde_json::json!({"links": report.take()}));
    }
}

/// Print a file's forms or analysis as EDN (#299).
fn analyze_command(
    imports: &[suss_reader::Symbol],
    file: Option<&str>,
    namespace: Option<&str>,
    paths: &[PathBuf],
    emit: args::AnalyzeEmit,
    pretty: bool,
    compile_fuel: Option<u64>,
) {
    use std::path::Path;
    use suss_compile::portable_analyze::{Emit, analyze_with_imports};
    let emit = match emit {
        args::AnalyzeEmit::Forms => Emit::Forms,
        args::AnalyzeEmit::Hir => Emit::Hir,
    };
    let document = analyze_with_imports(file.map(Path::new), namespace, paths, emit, compile_fuel, imports).and_then(|value| {
        let printed = if pretty {
            suss_reader::edn::print_pretty(&value)
        } else {
            suss_reader::edn::print(&value)
        };
        printed.map_err(|error| error.message)
    });
    match document {
        Ok(text) => println!("{text}"),
        Err(error) => {
            eprintln!("Error: {error}");
            std::process::exit(1);
        }
    }
}

/// Evaluate a single expression using WASM compilation and wasmtime
fn run_eval(paths: Vec<PathBuf>, expr: &str, fuel: Option<u64>, compile_fuel: Option<u64>) {
    match run_eval_compiled(paths, expr, None, fuel, compile_fuel, true, None) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

/// Execute native source with the same isolated compiled phases as the REPL.
fn run_eval_compiled(
    paths: Vec<PathBuf>,
    source: &str,
    path: Option<std::path::PathBuf>,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
    print_result: bool,
    argv: Option<&[String]>,
) -> Result<(), String> {
    let result = evaluate_source(paths, source, path, fuel, compile_fuel, argv, print_result, None)?;
    if print_result { println!("{result}"); }
    Ok(())
}

/// Receives the handles that interrupt a new session, before it runs code.
/// Returns false if the request was already interrupted.
type Started<'a> = &'a dyn Fn(Vec<suss_cli::portable_session::InterruptHandle>) -> bool;

fn evaluate_source(
    paths: Vec<PathBuf>,
    source: &str,
    path: Option<std::path::PathBuf>,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
    argv: Option<&[String]>,
    print_result: bool,
    started: Option<Started<'_>>,
) -> Result<String, String> {
    use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};
    let mut runtime = Session::new_repl_with_options(suss_cli::portable_session::SessionOptions { source_paths: paths, ..Default::default() }).map_err(|error| error.to_string())?;
    runtime.inherit_stdout().map_err(|error| error.to_string())?;
    let mut macros = CompiledMacros::new().map_err(|error| error.to_string())?;
    if let Some(started) = started
        && !started(vec![runtime.interrupt_handle(), macros.interrupt_handle()])
    {
        return Err("Interrupted".into());
    }
    if let Some(limit) = fuel {
        runtime.set_operation_fuel(limit);
    }
    if let Some(limit) = compile_fuel.or(fuel) {
        macros.set_operation_fuel(limit);
    }
    if let Some(args) = argv {
        let data = suss_reader::edn::to_string(&args).map_err(|e| e.to_string())?;
        let init = format!("(alter-var-root #'suss.core/*command-line-args* (constantly (seq {data})))");
        runtime.eval_with_macros(&init, &mut macros).map_err(|e| e.to_string())?;
    }
    let expression = path.is_none();
    let result = portable_repl::evaluate_script_with_display(&mut runtime, &mut macros, source, path, print_result)
        .map_err(|error| if expression {
            portable_repl::eval_error_display(&mut runtime, &macros, &error)
        } else {
            portable_repl::error_display(&mut runtime, &error)
        })?;
    Ok(result)
}

/// Run a Suss file using WASM compilation
fn run_file(paths: Vec<PathBuf>, path: &str, argv: Option<&[String]>, fuel: Option<u64>, compile_fuel: Option<u64>) {
    let contents = match suss_compile::portable::memory::read_source(std::path::Path::new(path)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading file '{}': {}", path, e);
            std::process::exit(1);
        }
    };

    // Each source form imports the same persistent runtime and compiled macro phase.
    if let Err(e) = run_eval_compiled(paths, &contents, Some(std::path::PathBuf::from(path)), fuel, compile_fuel, argv.is_none(), argv) {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

/// Compile native file or namespace input through the shared portable pipeline.
fn compile_source(
    link: &LinkOptions,
    resolution: &str,
    browser: bool,
    source_path: Option<&str>,
    namespace: Option<&str>,
    wit_path: &str,
    wit_world: Option<&str>,
    source_paths: &[PathBuf],
    exports: &[String],
    imports: &[String],
    output_path: &str,
    optimize: Option<suss_compile::portable::aot::optimize::OptimizeConfig>,
    compile_fuel: Option<u64>,
) {
    #[cfg(not(target_family = "wasm"))]
    let result = (|| -> Result<Vec<u8>, String> {
        use suss_reader::Symbol;
        let parse_mappings = |values: &[String], direction: &str| values
            .iter()
            .map(|mapping| {
                let (path, var) = mapping.split_once('=').ok_or_else(|| {
                    format!("Invalid {direction} mapping {mapping:?}; expected WIT-PATH=SUSS-VAR")
                })?;
                if path.is_empty()
                    || var.is_empty()
                    || var.contains('=')
                    || var.chars().any(char::is_whitespace)
                    || (var != "/" && var.split('/').any(str::is_empty))
                    || var.matches('/').count() > 1
                {
                    return Err(format!(
                        "Invalid {direction} mapping {mapping:?}; expected WIT-PATH=SUSS-VAR"
                    ));
                }
                Ok((path.to_owned(), Symbol::parse(var)))
            })
            .collect::<Result<Vec<_>, String>>();
        let prune_core = core_policy()?;
        let mappings = parse_mappings(exports, "export")?;
        let host_mappings = parse_mappings(imports, "import")?;
        let opt_key = match optimize {
            Some(cfg) => cfg.cache_key()?,
            None => "none".to_owned(),
        };
        let request = compile_request(&[
            ("resolution", resolution.into()),
            ("retention", project::Retention { tree_shake: prune_core.unwrap_or(browser), ..Default::default() }.key()),
            ("mode", if namespace.is_some() { "namespace" } else { "file" }.into()),
            ("source", source_path.unwrap_or_default().into()),
            ("namespace", namespace.unwrap_or_default().into()),
            ("wit", wit_path.into()),
            ("wit-world", format!("{wit_world:?}")),
            ("src", format!("{source_paths:?}")),
            ("exports", format!("{exports:?}")),
            ("imports", format!("{imports:?}")),
            ("compile-fuel", format!("{compile_fuel:?}")),
            ("optimize", opt_key),
            ("browser", browser.to_string()),
            ("prune-core", format!("{prune_core:?}")),
            ("link", format!("{link:?}")),
        ]);
        let options = suss_cli::portable_aot::AotOptions {
            exports: mappings,
            imports: host_mappings,
            infer_async_imports: true,
            compile_fuel,
            optimize: optimize.is_some(),
            optimize_config: optimize,
            prune_core,
            link: link.clone(),
            browser,
            ..Default::default()
        };
        let (mut outputs, _) = build_cache::builds::reuse_or_build(&request, || {
            compile_one(namespace, source_path, wit_path, wit_world, source_paths, &options)
                .map(|wasm| std::collections::BTreeMap::from([("component".to_owned(), wasm)]))
        })?;
        outputs.remove("component").ok_or_else(|| "Cached build lacks its component".to_owned())
    })();
    #[cfg(not(target_family = "wasm"))]
    fn compile_one(
        namespace: Option<&str>,
        source_path: Option<&str>,
        wit_path: &str,
        wit_world: Option<&str>,
        source_paths: &[std::path::PathBuf],
        options: &suss_cli::portable_aot::AotOptions,
    ) -> Result<Vec<u8>, String> {
        use std::path::Path;
        if let Some(namespace) = namespace {
            suss_cli::portable_aot::compile_namespace_with_options(
                namespace,
                Path::new(wit_path),
                wit_world,
                source_paths,
                options,
            )
        } else {
            suss_cli::portable_aot::compile_file_with_options(
                Path::new(source_path.expect("file input")),
                Path::new(wit_path),
                wit_world,
                source_paths,
                options,
            )
        }
    }
    #[cfg(target_family = "wasm")]
    let result: Result<Vec<u8>, String> = Err(
        "Portable file/namespace compilation in the component-host target remains unimplemented"
            .into(),
    );
    match result {
        Ok(wasm) => {
            #[cfg(not(target_family = "wasm"))]
            if browser {
                browser::publish(std::path::Path::new(output_path), &wasm);
                return;
            }
            if let Err(error) = build_cache::write_output(std::path::Path::new(output_path), &wasm) {
                eprintln!("Error writing output file '{output_path}': {error}");
                std::process::exit(1);
            }
            println!(
                "Compiled {} -> {output_path} ({} bytes)",
                namespace.or(source_path).expect("source input"),
                wasm.len()
            );
        }
        Err(error) => {
            eprintln!("Compilation error: {error}");
            std::process::exit(1);
        }
    }
}

/// Direct and on-disk commands share resolution, compilation and cache keys.
fn build_main(
    resolution: &str,
    source: Option<&str>,
    namespace: &str,
    paths: &[PathBuf],
    compile_fuel: Option<u64>,
    link: &LinkOptions,
) -> Vec<u8> {
    #[cfg(not(target_family = "wasm"))]
    let result = (|| -> Result<Vec<u8>, String> {
        // Resolve on every invocation so a newly ambiguous entry cannot hit a previous build.
        let path = match source {
            Some(path) => PathBuf::from(path),
            None => suss_compile::portable::resolve::locate_source(namespace, paths, 0..0)
                .map_err(|e| e.message)?,
        };
        let request = compile_request(&[
            ("mode", "main".into()),
            ("resolution", resolution.into()),
            ("retention", project::Retention::default().key()),
            ("link", format!("{link:?}")),
            ("source", format!("{path:?}")),
            ("namespace", namespace.into()),
            ("src", format!("{paths:?}")),
            ("compile-fuel", format!("{compile_fuel:?}")),
        ]);
        let (mut outputs, _) = build_cache::builds::reuse_or_build(&request, || {
            suss_cli::portable_aot::compile_main_with_link_options(
                &path, namespace, paths, compile_fuel, link,
            )
            .map(|wasm| std::collections::BTreeMap::from([("component".to_owned(), wasm)]))
        })?;
        outputs.remove("component").ok_or_else(|| "Cached build lacks its component".to_owned())
    })();
    #[cfg(target_family = "wasm")]
    let result: Result<Vec<u8>, String> = Err(
        "Portable official command compilation in the component-host target remains unimplemented"
            .into(),
    );
    result.unwrap_or_else(|e| {
        eprintln!("Compilation error: {e}");
        std::process::exit(1);
    })
}

/// Compile a project from deps.sus configuration
fn compile_project(
    link: &LinkOptions,
    browser: bool,
    flags: &args::GlobalFlags,
    build: Option<&str>,
    world: Option<&str>,
    config_path: Option<&str>,
    optimize: Option<Option<suss_compile::portable::aot::optimize::OptimizeConfig>>,
    compile_fuel: Option<u64>,
    check: bool,
) {
    use std::path::Path;

    let config_path = config_path.unwrap_or("deps.sus");

    let load = || {
        let (mut config, resolution, composition) = project::load_config(Path::new(config_path), flags, build, world)?;
        if browser {
            for world in config.worlds.values_mut() {
                world.browser = true;
            }
        }
        Ok::<_, String>((config, resolution, composition))
    };
    let (config, resolution, mut composition) = match load() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("Error loading config '{}': {}", config_path, e);
            std::process::exit(1);
        }
    };

    configure_cache(flags, config.build_dir.clone(), &config.base_dir);
    #[cfg(not(target_family = "wasm"))]
    let prune_core = core_policy().unwrap_or_else(|error| {
        eprintln!("Compilation error: {error}");
        std::process::exit(1)
    });
    #[cfg(not(target_family = "wasm"))]
    if check {
        let validation = (|| -> Result<(), String> {
            let worlds = suss_cli::portable_project::compile_project_with_link_options(
                &config, world, compile_fuel, optimize, prune_core, link,
            )?;
            let worlds = project::compose_outputs(composition.as_ref(), worlds)?;
            if worlds.is_empty() {
                return Err("No project worlds to check".into());
            }
            let engine = component::engine()?;
            for (name, bytes) in worlds {
                config.output_path(&name).map_err(|e| e.to_string())?;
                if config.worlds[&name].browser {
                    browser::package(&bytes)?;
                }
                wasmtime::component::Component::new(&engine, bytes)
                    .map_err(|e| format!("Invalid component {name}: {e:#}"))?;
                println!("Checked {name}");
            }
            Ok(())
        })();
        if let Err(e) = validation {
            eprintln!("Compilation error: {e}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(not(target_family = "wasm"))]
    let mut config = config;
    #[cfg(not(target_family = "wasm"))]
    let result = (|| -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        let opt_key = match optimize {
            Some(Some(cfg)) => format!("cli-{}", cfg.cache_key()?),
            Some(None) => "cli-none".to_owned(),
            None => {
                let any_optimized = config.worlds.iter().any(|(name, w)| {
                    world.is_none_or(|sel| sel == name)
                        && match w.optimize {
                            Some(per_world) => per_world.is_some(),
                            None => config.optimize.is_some(),
                        }
                });
                if any_optimized {
                    let version = suss_compile::portable::aot::optimize::binaryen_versions()?;
                    format!("config-binaryen-{version}")
                } else {
                    "config-none".to_owned()
                }
            }
        };
        let retention = config.worlds.iter()
            .filter(|(name, _)| world.is_none_or(|selected| selected == name.as_str()))
            .map(|(name, w)| (name, project::Retention {
                tree_shake: prune_core.unwrap_or(w.browser), ..Default::default()
            }.key())).collect::<std::collections::BTreeMap<_, _>>();
        let request = compile_request(&[
            ("mode", "project".into()),
            ("resolution", resolution.clone()),
            ("retention", serde_json::to_string(&retention).map_err(|e| e.to_string())?),
            ("config", config_path.into()),
            ("basis", project::cache_key(flags)),
            ("roots", format!("{:?}", config.src_paths)),
            ("world", format!("{world:?}")),
            ("compile-fuel", format!("{compile_fuel:?}")),
            ("optimize", opt_key),
            ("browser", browser.to_string()),
            ("prune-core", format!("{prune_core:?}")),
            ("link", format!("{link:?}")),
        ]);
        build_cache::builds::reuse_or_build(&request, || {
            // Reload under recording, so the manifest holds exactly the
            // configuration this build used; outputs follow the same one.
            let (fresh, current, wiring) = load()
                .map_err(|error| format!("Error loading config '{config_path}': {error}"))?;
            if current != resolution {
                return Err("Project resolution changed during compilation, retry the build".to_owned());
            }
            config = fresh;
            composition = wiring;
            suss_cli::portable_project::compile_project_with_link_options(&config, world, compile_fuel, optimize, prune_core, link)
        })
        .and_then(|(outputs, _)| project::compose_outputs(composition.as_ref(), outputs))
    })();
    #[cfg(target_family = "wasm")]
    let result: Result<std::collections::BTreeMap<String, Vec<u8>>, String> = Err(
        "Portable project compilation in the component-host target remains unimplemented".into(),
    );
    match result {
        Ok(results) => {
            #[cfg(not(target_family = "wasm"))]
            let mut packages = (|| -> Result<_, String> {
                suss_cli::portable_project::validate_outputs(&config, results.keys())
                    .map_err(|e| e.to_string())?;
                let mut packages = std::collections::BTreeMap::new();
                for (name, bytes) in &results {
                    if config.worlds[name].browser {
                        let path = config.output_path(name).map_err(|e| e.to_string())?;
                        packages.insert(name, browser::prepare(&path, bytes)?);
                    }
                }
                Ok(packages)
            })().unwrap_or_else(|error| {
                eprintln!("Compilation error: {error}");
                std::process::exit(1);
            });
            for (world_name, wasm) in &results {
                // Get the output path from config
                match config.output_path(world_name) {
                    Ok(output_path) => {
                        #[cfg(not(target_family = "wasm"))]
                        if let Some(files) = packages.remove(world_name) {
                            browser::publish_files(&output_path, Ok(files));
                            continue;
                        }
                        // Create parent directories if needed
                        if let Some(parent) = output_path.parent() {
                            if !parent.exists() {
                                if let Err(e) = std::fs::create_dir_all(parent) {
                                    eprintln!("Error creating directory '{}': {}", parent.display(), e);
                                    std::process::exit(1);
                                }
                            }
                        }

                        if let Err(e) = build_cache::write_output(&output_path, wasm) {
                            eprintln!("Error writing '{}': {}", output_path.display(), e);
                            std::process::exit(1);
                        }
                        println!("Compiled {} -> {} ({} bytes)",
                                 world_name, output_path.display(), wasm.len());
                    }
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        std::process::exit(1);
                    }
                }
            }

            if results.is_empty() {
                println!("No worlds to compile");
            } else {
                println!("\nSuccessfully compiled {} world(s)", results.len());
            }
        }
        Err(e) => {
            eprintln!("Compilation error: {}", e);
            std::process::exit(1);
        }
    }
}

/// SIGINT interrupts the running evaluation (Runtime or macro phase) and returns
/// to the prompt; line editing handles Ctrl-C at the prompt itself.
#[cfg(all(unix, not(all(feature = "component", target_family = "wasm"))))]
mod repl_interrupt {
    use nix::sys::signal::{sigaction, SaFlags, SigAction, SigHandler, SigSet, Signal};
    use std::sync::OnceLock;
    use suss_cli::portable_session::InterruptHandle;

    static HANDLES: OnceLock<[InterruptHandle; 2]> = OnceLock::new();
    static WAKE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

    extern "C" fn on_sigint(_: nix::libc::c_int) {
        // Async-signal-safe: an atomic store and an atomic epoch increment.
        if let Some(handles) = HANDLES.get() {
            for handle in handles {
                handle.interrupt();
            }
        }
        let fd = WAKE.load(std::sync::atomic::Ordering::Relaxed);
        if fd >= 0 {
            // A full nonblocking pipe already records a pending interrupt.
            let byte = [1u8];
            unsafe { nix::libc::write(fd, byte.as_ptr().cast(), 1); }
        }
    }

    pub struct WakePipe {
        pub read: std::os::fd::OwnedFd,
        _write: std::os::fd::OwnedFd,
    }
    impl Drop for WakePipe {
        fn drop(&mut self) {
            WAKE.store(-1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    pub fn wake_pipe() -> std::io::Result<WakePipe> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let mut fds = [-1; 2];
        if unsafe { nix::libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        for fd in [&read, &write] {
            if unsafe { nix::libc::fcntl(fd.as_raw_fd(), nix::libc::F_SETFL, nix::libc::O_NONBLOCK) } < 0
                || unsafe { nix::libc::fcntl(fd.as_raw_fd(), nix::libc::F_SETFD, nix::libc::FD_CLOEXEC) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        WAKE.store(write.as_raw_fd(), std::sync::atomic::Ordering::Relaxed);
        Ok(WakePipe { read, _write: write })
    }

    pub fn install(runtime: InterruptHandle, macros: InterruptHandle) {
        if HANDLES.set([runtime, macros]).is_err() {
            return;
        }
        let action = SigAction::new(
            SigHandler::Handler(on_sigint),
            SaFlags::SA_RESTART,
            SigSet::empty(),
        );
        // SAFETY: the handler only performs async-signal-safe atomic operations.
        if let Err(error) = unsafe { sigaction(Signal::SIGINT, &action) } {
            eprintln!("Warning: Ctrl-C cannot interrupt evaluation: {error}");
        }
    }
}

/// Preserve legacy --fuel for both operation budgets, then apply the explicit
/// compilation/Macro override independently of flag order. An interactive REPL
/// has no default bound, as in Clojure: Ctrl-C interrupts through epochs, not
/// fuel. Unattended paths (AOT, -e, embedded sessions) keep finite defaults.
fn apply_repl_fuel_limits(
    session: &mut suss_cli::portable_session::Session,
    macros: &mut suss_cli::portable_macros::CompiledMacros,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
) {
    let (evaluation, compilation) = repl_fuel_limits(fuel, compile_fuel);
    session.set_operation_fuel(evaluation);
    macros.set_operation_fuel(compilation);
}

/// Evaluation and compilation/Macro budgets for one REPL input.
fn repl_fuel_limits(fuel: Option<u64>, compile_fuel: Option<u64>) -> (u64, u64) {
    let evaluation = fuel.unwrap_or(u64::MAX);
    (evaluation, compile_fuel.unwrap_or(evaluation))
}

/// Run each input in the same Store using independently compiled fragments.
#[cfg(unix)]
fn run_repl(paths: Vec<PathBuf>, fuel: Option<u64>, compile_fuel: Option<u64>, expansion_fuel: Option<u64>, basis: Option<suss_deps::Basis>, locked: bool) {
    use std::{io::{self, IsTerminal}, os::fd::AsFd};
    use suss_cli::{portable_macros::CompiledMacros, portable_session::Session};
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let mut session = Session::new_repl_with_options(suss_cli::portable_session::SessionOptions { source_paths: paths, ..Default::default() })?;
        session.inherit_stdout()?;
        let mut macros = CompiledMacros::new()?;
        macros.set_repl_expansion_fuel(expansion_fuel);
        apply_repl_fuel_limits(&mut session, &mut macros, fuel, compile_fuel);
        let stdin = io::stdin();
        if stdin.is_terminal() {
            println!("Suss v{} - compiled REPL", env!("CARGO_PKG_VERSION"));
            println!("Type :quit to exit, :reset to reset the session.");
        }
        let mut host = native_repl_host::NativeReplHost::new(
            session, macros, stdin.as_fd(), io::stdout(), io::stderr(),
        )?;
        host.project = basis.map(|basis| (basis, locked));
        let wake = repl_interrupt::wake_pipe()?;
        let (runtime, macros) = host.interrupt_handles();
        repl_interrupt::install(runtime, macros);
        let mut input = terminal_input::TerminalInput::new(
            stdin.as_fd(), Some(wake.read.as_fd()), io::stdout(),
        )?;
        if stdin.is_terminal() {
            if let Err(error) = input.enable_history() { eprintln!("REPL history disabled: {error}"); }
        }
        session_event_loop::run(&mut host, &mut input).map_err(|error| {
            match error {
                session_event_loop::LoopError::Input(error) => Box::new(error) as Box<dyn std::error::Error>,
                session_event_loop::LoopError::Host(error) => Box::new(error) as Box<dyn std::error::Error>,
            }
        })
    })();
    if let Err(error) = result {
        eprintln!("Error: {error}");
    }
}

#[cfg(not(unix))]
fn run_repl(paths: Vec<PathBuf>, fuel: Option<u64>, compile_fuel: Option<u64>, expansion_fuel: Option<u64>) {
    use std::io::{self, BufRead, IsTerminal};
    use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};

    let mut session = match Session::new_repl_with_options(suss_cli::portable_session::SessionOptions { source_paths: paths, ..Default::default() }).and_then(|mut session| { session.inherit_stdout()?; Ok(session) }) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("Error: {error}");
            return;
        }
    };
    let mut macros = match CompiledMacros::new() {
        Ok(macros) => macros,
        Err(error) => {
            eprintln!("Error: {error}");
            return;
        }
    };
    macros.set_repl_expansion_fuel(expansion_fuel);
    apply_repl_fuel_limits(&mut session, &mut macros, fuel, compile_fuel);
    // Reset replaces both sessions in place and keeps their interrupt handles.
    #[cfg(unix)]
    repl_interrupt::install(session.interrupt_handle(), macros.interrupt_handle());
    let mut display = portable_repl::NativeDisplay::default();
    let interactive = io::stdin().is_terminal();
    let mut editor = if interactive {
        println!("Suss v{} - compiled REPL", env!("CARGO_PKG_VERSION"));
        println!("Type :quit to exit, :reset to reset the session.");
        match DefaultEditor::new() {
            Ok(editor) => Some(editor),
            Err(error) => {
                eprintln!("Error: {error}");
                return;
            }
        }
    } else {
        None
    };
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut input = String::new();
    loop {
        let line = if let Some(editor) = editor.as_mut() {
            let prompt = if input.is_empty() {
                format!("{}=> ", session.current_namespace())
            } else {
                "...=> ".into()
            };
            match editor.readline(&prompt) {
                Ok(line) => {
                    let _ = editor.add_history_entry(&line);
                    line
                }
                Err(ReadlineError::Interrupted) => {
                    input.clear();
                    println!("^C");
                    continue;
                }
                Err(ReadlineError::Eof) => break,
                Err(error) => {
                    eprintln!("Error: {error}");
                    break;
                }
            }
        } else {
            match lines.next() {
                Some(Ok(line)) => line,
                Some(Err(error)) => {
                    eprintln!("Error: {error}");
                    break;
                }
                None => break,
            }
        };
        if input.is_empty() {
            match line.trim() {
                "" => continue,
                ":quit" => break,
                ":reset" => {
                    match portable_repl::reset_compiled(&mut session, &mut macros) {
                        Ok(()) => { display.clear(); println!("nil"); },
                        Err(error) => eprintln!("Error: {error}"),
                    };
                    continue;
                }
                _ => {}
            }
        }
        if input.is_empty() {
            let mut words = line.split_whitespace();
            let command = words.next().unwrap_or("");
            if matches!(command, ":load" | ":reload" | ":reload-all" | ":in-ns") {
                let Some(namespace) = words.next().filter(|_| words.next().is_none()) else {
                    eprintln!("Error: {command} expects one namespace name");
                    continue;
                };
                let result = portable_repl::namespace_command(
                    &mut session, &mut macros, command, namespace,
                );
                match result {
                    Ok(()) => println!("nil"),
                    Err(error) => eprintln!(
                        "Error: {}",
                        portable_repl::repl_error_display(&mut session, &macros, &error)
                    ),
                }
                continue;
            }
        }
        input.push_str(&line);
        input.push('\n');
        match suss_compile::portable::memory::read_forms(&input, None) {
            Ok(forms) if forms.is_empty() => {
                input.clear();
                continue;
            }
            Err(error) if error.expected.iter().any(|hint| hint == "more input") => continue,
            _ => {}
        }
        match portable_repl::evaluate_compiled_with_display(&mut session, &mut macros, &input, &mut display) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!(
                "Error: {}",
                portable_repl::repl_error_display(&mut session, &macros, &error)
            ),
        }
        input.clear();
    }
    if !input.is_empty() {
        // Incomplete EOF is a located compilation failure, never a partial eval.
        if let Err(error) = portable_repl::evaluate_compiled_with_display(&mut session, &mut macros, &input, &mut display) {
            eprintln!(
                "Error: {}",
                portable_repl::repl_error_display(&mut session, &macros, &error)
            );
        }
    }
}


#[cfg(test)]
mod repl_fuel_tests {
    use super::apply_repl_fuel_limits;
    use suss_cli::{portable_macros::CompiledMacros, portable_repl, portable_session::Session};
    use suss_compile::portable::{ExpansionHost, DEFAULT_OPERATION_FUEL};

    #[test]
    fn repl_limits_default_to_unbounded_with_legacy_and_independent_compile_options() {
        let mut runtime = Session::new_repl().unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        // Embedded sessions keep the finite default; only the REPL lifts it (#289).
        assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
        assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 10_000_000);
        for (eval, compile, expected_eval, expected_compile) in [
            (None, None, u64::MAX, u64::MAX),
            (Some(37), None, 37, 37),
            (None, Some(59), u64::MAX, 59),
            (Some(37), Some(59), 37, 59),
            (Some(0), None, 0, 0),
            (Some(37), Some(0), 37, 0),
            (Some(0), Some(59), 0, 59),
        ] {
            // Pure configuration cases; no guest operation at tiny/zero fuel.
            runtime.set_operation_fuel(DEFAULT_OPERATION_FUEL);
            macros.set_operation_fuel(DEFAULT_OPERATION_FUEL);
            apply_repl_fuel_limits(&mut runtime, &mut macros, eval, compile);
            assert_eq!(runtime.options().fuel_per_operation, expected_eval);
            assert_eq!(ExpansionHost::expansion_work_fuel(&macros), expected_compile);
        }
    }

    #[test]
    fn repl_reset_preserves_distinct_finite_operation_budgets() {
        let mut runtime = Session::new_repl().unwrap();
        let mut macros = CompiledMacros::new().unwrap();
        apply_repl_fuel_limits(&mut runtime, &mut macros, Some(10_000_000), Some(20_000_000));
        assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
        assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 20_000_000);
        portable_repl::reset_compiled(&mut runtime, &mut macros).unwrap();
        assert_eq!(runtime.options().fuel_per_operation, 10_000_000);
        assert_eq!(ExpansionHost::expansion_work_fuel(&macros), 20_000_000);
        assert_eq!(portable_repl::evaluate_compiled(&mut runtime, &mut macros, "(+ 40 3)").unwrap(), "43");
    }
}
