//! Command-line argument parsing for Suss CLI
//!
//! Uses lexopt for minimal, WASM-compatible argument parsing.
//! Follows Clojure CLI conventions.

mod wit;
mod compose;
use lexopt::prelude::*;
use suss_compile::portable::aot::LinkOptions;
use suss_compile::portable::aot::optimize::{OptLevel, OptimizeConfig};

#[derive(Debug, Default)]
pub struct Grants {
    pub directories: Vec<DirectoryGrant>,
    pub environment: Vec<String>,
    pub loopback: bool,
}

#[derive(Debug)]
pub struct DirectoryGrant {
    pub host: String,
    pub guest: String,
    pub writable: bool,
}

#[derive(Debug)]
pub struct HttpRequest {
    pub path: String,
    pub next: Option<String>,
}

/// Commands supported by the Suss CLI
#[derive(Debug)]
pub enum Command {
    Migrate { dry_run: bool },
    Import { path: String, world: Option<String> },
    Compatibility(crate::compatibility::Request),
    New { template: String, name: String },
    Doctor,
    Test(crate::test_runner::Request),
    MainMode(Vec<String>),
    ExecMode(Vec<String>),
    Invoke(String),
    Deps(DependencyAction),
    Basis { contracts_only: bool, json: bool, namespace: Option<String>, resource: Option<String> },
    Main { namespace: String, args: Vec<String> },
    /// Start the REPL; legacy `fuel` sets both budgets, then `compile_fuel` overrides compilation/Macro.
    Watch(crate::watch::Request),
    Nrepl { port: u16, build: Option<String> },
    Repl { build: Option<String>, fuel: Option<u64>, compile_fuel: Option<u64> },
    /// Evaluate an expression and print the result
    Eval { expr: String, fuel: Option<u64>, compile_fuel: Option<u64> },
    /// Run a file
    RunFile { path: String, argv: Option<Vec<String>>, fuel: Option<u64>, compile_fuel: Option<u64> },
    /// Compile a source file to a WASM component (file mode with WIT)
    CompileFile {
        link: LinkOptions,
        browser: bool,
        source: String,
        world_wit: String,
        wit_world: Option<String>,
        src_paths: Vec<String>,
        exports: Vec<String>,
        imports: Vec<String>,
        output: String,
        optimize: Option<OptimizeConfig>,
        compile_fuel: Option<u64>,
    },
    /// Compile a source file to a CLI command component (main mode)
    CompileMain {
        link: LinkOptions,
        source: Option<String>,
        namespace: String,
        src_paths: Vec<String>,
        output: String,
        optimize: Option<OptimizeConfig>,
        compile_fuel: Option<u64>,
    },
    /// Compile from a namespace with multi-file support
    CompileNamespace {
        link: LinkOptions,
        browser: bool,
        /// Entry namespace (e.g., "myapp.core")
        namespace: String,
        /// Source directories to search
        src_paths: Vec<String>,
        /// WIT world definition file
        world_wit: String,
        wit_world: Option<String>,
        exports: Vec<String>,
        imports: Vec<String>,
        /// Output path
        output: String,
        optimize: Option<OptimizeConfig>,
        compile_fuel: Option<u64>,
    },
    /// Compile a project from its manifest
    CompileProject {
        build: Option<String>,
        link: LinkOptions,
        browser: bool,
        check: bool,
        /// Optional specific world to compile (if None, compile all)
        world: Option<String>,
        /// Optional config file path (defaults to the nearest manifest)
        config_path: Option<String>,
        /// Optional CLI override: `None` inherits the manifest, `Some(None)` disables (`--no-optimize`),
        /// `Some(Some(cfg))` overrides all worlds with `cfg`.
        optimize: Option<Option<OptimizeConfig>>,
        compile_fuel: Option<u64>,
    },
    /// Run a compiled WASM component
    Run {
        build: Option<String>,
        grants: Grants,
        http: Option<HttpRequest>,
        optimize: Option<OptimizeConfig>,
        /// Path to the WASM component
        component_path: String,
        /// Function to invoke
        invoke: String,
        /// Default command invocation sends arguments to WASI; explicit calls
        /// parse them against the selected function's component types.
        command_mode: bool,
        /// Arguments to pass to the function
        args: Vec<String>,
    },
    /// Inspect or clean the persistent build directory
    Cache { action: CacheAction },
    /// Print a file's forms or analysis as EDN
    Lint { tool: String, file: String },
    Analyze {
        index: Option<bool>,
        world: Option<String>,
        imports: Vec<suss_reader::Symbol>,
        file: Option<String>,
        namespace: Option<String>,
        src_paths: Vec<String>,
        emit: AnalyzeEmit,
        pretty: bool,
        compile_fuel: Option<u64>,
    },
    /// Print help message
    Help,
    /// Print version
    Version,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheAction {
    /// Print the selected build directory and its cached size
    Info,
    /// Remove cached state from the selected build directory
    Clean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalyzeEmit {
    /// The forms as read, with their source positions
    Forms,
    /// The analyzer's nodes
    Hir,
}

#[derive(Debug)]
pub enum DependencyAction {
    Compose(compose::Request),
    Wit(wit::Request),
    Prep,
    Prefetch,
    Lock,
    Update,
    Verify,
    Check,
    Outdated,
    Path,
    Tree,
    Trace,
    Describe,
    List,
    Find(String),
    Why(String),
}

/// Global options, accepted before the command: they select the persistent
/// build directory for every command (#272).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalFlags {
    pub allow_build: bool,
    pub locked: bool,
    pub offline: bool,
    pub prefetch: bool,
    pub tool: bool,
    pub config: Option<String>,
    pub aliases: Vec<String>,
    pub extra: Option<String>,
    pub repro: bool,
    pub clojure_user: bool,
    pub expansion_fuel: Option<u64>,
    pub build_dir: Option<String>,
    pub no_cache: bool,
}

/// Parse command-line arguments into global options and a Command
pub fn parse_args() -> Result<(GlobalFlags, Command), lexopt::Error> {
    parse_invocation(lexopt::Parser::from_env())
}

#[cfg(test)]
fn parse_command(parser: lexopt::Parser) -> Result<Command, lexopt::Error> {
    parse_invocation(parser).map(|(_, command)| command)
}

pub(crate) fn parse_invocation(mut parser: lexopt::Parser) -> Result<(GlobalFlags, Command), lexopt::Error> {
    let mut flags = GlobalFlags::default();
    let mut fuel = None;
    let mut compile_fuel = None;
    // Global options precede the command, so command arguments (such as `-e`
    // expressions or `run` arguments) are never mistaken for them.
    let command = loop {
        match parser.next()? {
            Some(Short('P')) => flags.prefetch = true,
            Some(Long("allow-build")) => flags.allow_build = true,
            Some(Long("locked")) => flags.locked = true,
            Some(Long("offline")) => flags.offline = true,
            Some(Short('S')) => match parser.value()?.string()?.as_str() {
                op @ ("path" | "tree" | "trace" | "describe") => {
                    if let Some(arg) = parser.next()? { return Err(arg.unexpected()); }
                    break Command::Deps(match op {
                        "path" => DependencyAction::Path,
                        "tree" => DependencyAction::Tree,
                        "trace" => DependencyAction::Trace,
                        _ => DependencyAction::Describe,
                    })
                }
                "repro" => flags.repro = true,
                "deps" => flags.extra = Some(parser.value()?.string()?),
                other => return Err(format!("unsupported -S option: {other}").into()),
            },
            Some(Long("clojure-user")) => flags.clojure_user = true,
            Some(Short('J')) => return Err("-J JVM flags are unsupported by Suss".into()),
            Some(Short(mode @ ('A' | 'M' | 'X' | 'T'))) => {
                if let Some(value) = parser.optional_value() {
                    let value = value.string()?;
                    let aliases = value.strip_prefix(':').ok_or("expected :alias after -A, -M, -X or -T")?;
                    for name in aliases.split(':') {
                        if name.is_empty() { return Err("empty alias name".into()); }
                        flags.aliases.push(name.to_owned());
                    }
                }
                if mode != 'A' && (fuel.is_some() || compile_fuel.is_some()) {
                    return Err("budget flags before a command require -e".into());
                }
                if matches!(mode, 'X' | 'T') {
                    flags.tool = mode == 'T';
                    break Command::ExecMode(parser.raw_args()?.map(|arg| arg.string()).collect::<Result<_, _>>()?);
                }
                if mode == 'M' {
                    break Command::MainMode(parser.raw_args()?.map(|arg| arg.string()).collect::<Result<_, _>>()?);
                }
            }
            Some(Long("config")) => flags.config = Some(parser.value()?.string()?),
            Some(Long("build-dir")) => flags.build_dir = Some(parser.value()?.string()?),
            Some(Long("expansion-fuel")) => flags.expansion_fuel = Some(parser.value()?.parse()?),
            Some(Long("no-cache")) => flags.no_cache = true,
            Some(Long("fuel")) => fuel = Some(parser.value()?.parse()?),
            Some(Long("compile-fuel")) => compile_fuel = Some(parser.value()?.parse()?),
            Some(Short('e')) => {
                let expr = parser.value()?.string()?;
                break parse_evaluation(&mut parser, Some(expr), fuel, compile_fuel)?;
            }
            _ if fuel.is_some() || compile_fuel.is_some() => {
                return Err("budget flags before a command require -e".into());
            }
            None => break Command::Repl { build: None, fuel: None, compile_fuel: None },
            Some(Short('h')) | Some(Long("help")) => break Command::Help,
            Some(Short('V')) | Some(Long("version")) => break Command::Version,
            Some(Short('r')) => break parse_evaluation(&mut parser, None, None, None)?,
            Some(Short('m')) => {
                let namespace = parser.value()?.string()?;
                let args = parser.raw_args()?.map(|arg| arg.string()).collect::<Result<_, _>>()?;
                break Command::Main { namespace, args };
            }
            Some(Value(val)) => {
                let val_str = val.string()?;
                let first = parser.try_raw_args().and_then(|args| args.peek().map(|arg| arg.to_owned()));
                if first.is_some_and(|arg| arg == "--help" || arg == "-h") {
                    break Command::Help;
                }
                break match val_str.as_str() {
                    "dev" | "watch" => Command::Watch(crate::watch::parse(&mut parser, val_str == "dev")?),
                    "nrepl" => {
                        let (mut port, mut build) = (None, None);
                        while let Some(arg) = parser.next()? {
                            match arg {
                                Long("build") if build.is_none() => build = Some(parser.value()?.string()?),
                                Long("port") if port.is_none() => port = Some(parser.value()?.parse()?),
                                other => return Err(other.unexpected()),
                            }
                        }
                        Command::Nrepl { port: port.unwrap_or(0), build }
                    }
                    "repl" => parse_evaluation(&mut parser, None, None, None)?,
                    "new" => {
                        let template = parser.value()?.string()?;
                        let name = parser.value()?.string()?;
                        if let Some(extra) = parser.next()? { return Err(extra.unexpected()); }
                        Command::New { template, name }
                    }
                    "config" => {
                        let action = parser.value()?.string()?;
                        let mut dry_run = false;
                        let mut path = None;
                        let mut world = None;
                        while let Some(arg) = parser.next()? {
                            match arg {
                                Long("dry-run") => dry_run = true,
                                Long("world") if action == "import" && world.is_none() => world = Some(parser.value()?.string()?),
                                Value(v) if action == "import" && path.is_none() => path = Some(v.string()?),
                                other => return Err(other.unexpected()),
                            }
                        }
                        match action.as_str() {
                            "migrate" => Command::Migrate { dry_run },
                            "import" => Command::Import { path: path.ok_or("expected config import FILE [--world NAME]")?, world },
                            _ => return Err("expected config migrate or config import".into()),
                        }
                    }
                    "compatibility" => Command::Compatibility(crate::compatibility::parse(&mut parser)?),
                    "compose" => Command::Deps(DependencyAction::Compose(compose::parse(&mut parser)?)),
                    "test" => Command::Test(crate::test_runner::parse(&mut parser)?),
                    "wit" => Command::Deps(DependencyAction::Wit(wit::parse(&mut parser)?)),
                    "deps" => {
                        let action = match parser.value()?.string()?.as_str() {
                            "prep" => DependencyAction::Prep,
                            "lock" => DependencyAction::Lock,
                            "update" => DependencyAction::Update,
                            "verify" => DependencyAction::Verify,
                            "check" => DependencyAction::Check,
                            "outdated" => DependencyAction::Outdated,
                            "list" => DependencyAction::List,
                            "why" => DependencyAction::Why(parser.value()?.string()?),
                            "find" => DependencyAction::Find(parser.value()?.string()?),
                            _ => return Err("expected deps prep, lock, update, verify, check, outdated, list, why <lib> or find <ns>".into()),
                        };
                        if let Some(arg) = parser.next()? { return Err(arg.unexpected()); }
                        Command::Deps(action)
                    }
                    "basis" => {
                        let mut json = false;
                        let mut contracts_only = false;
                        let mut resource = None;
                        let mut namespace = None;
                        while let Some(arg) = parser.next()? {
                            match arg {
                                Long("contracts-only") => contracts_only = true,
                                Long("resource") => resource = Some(parser.value()?.string()?),
                                Long("format") => json = match parser.value()?.string()?.as_str() {
                                    "edn" => false,
                                    "json" => true,
                                    _ => return Err("basis --format expects edn or json".into()),
                                },
                                Short('n') | Long("namespace") => namespace = Some(parser.value()?.string()?),
                                other => return Err(other.unexpected()),
                            }
                        }
                        if resource.is_some() && namespace.is_some() { return Err("choose -n or --resource".into()); }
                        Command::Basis { contracts_only, json, namespace, resource }
                    }
                    "compile" => parse_compile(&mut parser, false)?,
                    "check" => parse_compile(&mut parser, true)?,
                    "doctor" => {
                        if let Some(arg) = parser.next()? {
                            return Err(arg.unexpected());
                        }
                        Command::Doctor
                    }
                    "run" => parse_run(&mut parser)?,
                    "cache" => parse_cache(&mut parser)?,
                    "lint" => {
                        if !matches!(parser.next()?, Some(Long("tool"))) {
                            return Err("lint requires --tool clj-kondo|clojure-lsp|cljfmt FILE".into());
                        }
                        let tool = parser.value()?.string()?;
                        let file = parser.value()?.string()?;
                        if let Some(extra) = parser.next()? { return Err(extra.unexpected()); }
                        Command::Lint { tool, file }
                    }
                    "analyze" => parse_analyze(&mut parser)?,
                    _ => {
                        let (fuel, compile_fuel) = parse_limits(&mut parser, None, None)?;
                        Command::RunFile { path: val_str, argv: None, fuel, compile_fuel }
                    }
                };
            }
            Some(arg) => return Err(arg.unexpected()),
        }
    };
    let command = if flags.prefetch {
        if !matches!(command, Command::MainMode(_) | Command::ExecMode(_) | Command::Repl { .. }) {
            return Err("-P expects optional -M, -X or -T aliases".into());
        }
        Command::Deps(DependencyAction::Prefetch)
    } else { command };
    Ok((flags, command))
}

/// Parse the compile subcommand arguments
///
/// Supports four modes:
/// 1. File mode: `suss compile src.sus -w world.wit -o out.wasm`
/// 2. Main mode: `suss compile [src.sus] -m namespace -o out.wasm`
/// 3. Namespace mode: `suss compile -n myapp.core --src src -w world.wit -o out.wasm`
/// 4. Project mode: `suss compile` or `suss compile --world :app/v1`
fn parse_compile(parser: &mut lexopt::Parser, check: bool) -> Result<Command, lexopt::Error> {
    let mut link = LinkOptions::default();
    let mut source: Option<String> = None;
    let mut world_wit: Option<String> = None;
    let mut main_ns: Option<String> = None;
    let mut entry_ns: Option<String> = None;
    let mut src_paths: Vec<String> = Vec::new();
    let mut output: Option<String> = None;
    let mut browser = false;
    let mut build = None;
    let mut world_target: Option<String> = None;
    let mut config_path: Option<String> = None;
    let mut optimize_enabled = false;
    let mut no_optimize = false;
    let mut opt_level = OptLevel::O3;
    let mut closed_world = false;
    let mut merge_sources = false;
    let mut saw_no_optimize = false;
    let mut compile_fuel = None;
    let mut wit_world = None;
    let mut exports = Vec::new();
    let mut imports = Vec::new();

    while let Some(arg) = parser.next()? {
        match arg {
            Long(option @ ("tree-shake" | "no-tree-shake")) => {
                let value = option == "tree-shake";
                if link.tree_shake.replace(value).is_some_and(|old| old != value) {
                    return Err("--tree-shake conflicts with --no-tree-shake".into());
                }
            }
            Long("link-report") => { link.report.get_or_insert_default(); }
            Long("why-kept") => { link.report.get_or_insert_default().queries.insert(parser.value()?.string()?); }
            Long("keep-var") => { link.keep_vars.insert(parser.value()?.string()?); }
            Long("keep-ns") => { link.keep_namespaces.insert(parser.value()?.string()?); }
            Long("target") => {
                let name = parser.value()?.string()?;
                if name != "browser" || browser {
                    return Err(lexopt::Error::Custom(format!("Unknown or repeated compilation target {name:?}, expected browser").into()));
                }
                browser = true;
            }
            Short('w') | Long("wit") => {
                // -w/--wit for WIT file in file mode
                world_wit = Some(parser.value()?.string()?);
            }
            Short('m') | Long("main") => {
                // -m/--main for main mode (CLI command component)
                main_ns = Some(parser.value()?.string()?);
            }
            Short('n') | Long("namespace") => {
                // -n/--namespace for namespace mode (multi-file)
                entry_ns = Some(parser.value()?.string()?);
            }
            Long("src") | Long("src-path") => {
                // --src/--src-path for source directories in namespace mode
                src_paths.push(parser.value()?.string()?);
            }
            Long(option @ ("build" | "world")) => {
                let target = if option == "build" { &mut build } else { &mut world_target };
                if target.replace(parser.value()?.string()?).is_some() {
                    return Err("Select one project --world or --build".into());
                }
            }
            Long("compile-fuel") => compile_fuel = Some(parser.value()?.parse()?),
            Long("wit-world") => wit_world = Some(parser.value()?.string()?),
            Long("export") => exports.push(parser.value()?.string()?),
            Long("import") => imports.push(parser.value()?.string()?),
            Short('o') | Long("output") => {
                output = Some(parser.value()?.string()?);
            }
            Short('c') | Long("config") => {
                config_path = Some(parser.value()?.string()?);
            }
            Short('O') | Long("optimize") => {
                optimize_enabled = true;
                no_optimize = false;
            }
            Long("no-optimize") => {
                saw_no_optimize = true;
                optimize_enabled = false;
                no_optimize = true;
            }
            Long("opt-level") => {
                let raw = parser.value()?.string()?;
                opt_level = OptLevel::parse(&raw).map_err(lexopt::Error::from)?;
                optimize_enabled = true;
                no_optimize = false;
            }
            Long("merge-sources") => {
                merge_sources = true;
                optimize_enabled = true;
                no_optimize = false;
            }
            Long("closed-world") => {
                closed_world = true;
                optimize_enabled = true;
                no_optimize = false;
            }
            Value(path) if source.is_none() => {
                source = Some(path.string()?);
            }
            _ => return Err(arg.unexpected()),
        }
    }

    if merge_sources && (saw_no_optimize || closed_world || main_ns.is_some()) {
        return Err(lexopt::Error::Custom(
            "--merge-sources cannot be combined with --no-optimize, --closed-world or --main".into(),
        ));
    }
    let optimize = optimize_enabled.then_some(OptimizeConfig {
        level: opt_level,
        closed_world,
        merge_sources,
    });

    if browser && main_ns.is_some() {
        return Err(lexopt::Error::Custom("--target browser requires a library world and cannot use --main".into()));
    }
    if browser && (entry_ns.is_some() || (source.is_some() && world_wit.is_some())) {
        world_wit.get_or_insert_with(|| "world.wit".into());
        output.get_or_insert_with(|| "dist".into());
    }
    if build.is_some() && (entry_ns.is_some() || world_target.is_some() || main_ns.is_some() || world_wit.is_some()) {
        return Err("--build selects a project target and cannot be combined with --world, --wit, --main or --namespace".into());
    }
    if check && (entry_ns.is_some() || main_ns.is_some() || world_wit.is_some()) {
        return Err(lexopt::Error::Custom("check requires project mode".into()));
    }
    if entry_ns.is_some() && (source.is_some() || main_ns.is_some()) {
        return Err(lexopt::Error::Custom(
            "--namespace cannot be combined with a source file or --main".into(),
        ));
    }
    if main_ns.is_some()
        && (world_wit.is_some() || world_target.is_some() || config_path.is_some())
    {
        return Err(lexopt::Error::Custom(
            "--main uses the official command world and cannot be combined with --wit, --world or --config".into(),
        ));
    }
    if entry_ns.is_some() && world_wit.is_none() {
        return Err(lexopt::Error::Custom(
            "--namespace requires -w/--wit".into(),
        ));
    }
    if entry_ns.is_some() && (world_target.is_some() || config_path.is_some()) {
        return Err(lexopt::Error::Custom(
            "--namespace cannot be combined with project --world or --config".into(),
        ));
    }
    if (wit_world.is_some() || !exports.is_empty())
        && !(world_wit.is_some() && main_ns.is_none() && (source.is_some() || entry_ns.is_some()))
    {
        return Err(lexopt::Error::Custom(
            "--wit-world and --export require file or namespace mode with -w/--wit".into(),
        ));
    }
    if !imports.is_empty() && !(world_wit.is_some() && main_ns.is_none() && (source.is_some() || entry_ns.is_some())) {
        return Err(lexopt::Error::Custom("--import requires file or namespace mode with -w/--wit".into()));
    }
    link.validate().map_err(lexopt::Error::from)?;
    // Determine mode based on arguments
    if entry_ns.is_some() && world_wit.is_some() {
        // Namespace mode: compile from entry namespace with multi-file support
        let namespace = entry_ns.unwrap();
        let world_wit = world_wit.unwrap();

        // Default output based on namespace
        let output = output.unwrap_or_else(|| {
            let name = namespace.split('.').last().unwrap_or(&namespace);
            format!("{}.wasm", name)
        });

        Ok(Command::CompileNamespace {
            link,
            browser,
            namespace,
            src_paths,
            world_wit,
            wit_world,
            exports,
            imports,
            output,
            optimize,
            compile_fuel,
        })
    } else if let Some(namespace) = main_ns {
        let output = output.unwrap_or_else(|| {
            let stem = source.as_deref().unwrap_or_else(|| namespace.rsplit('.').next().unwrap());
            std::path::Path::new(stem).with_extension("wasm").to_string_lossy().into_owned()
        });
        Ok(Command::CompileMain {
            link,
            source,
            namespace,
            src_paths,
            output,
            optimize,
            compile_fuel,
        })
    } else if source.is_some() && world_wit.is_some() {
        // File mode: explicit source and WIT
        let source = source.unwrap();
        let output = output.unwrap_or_else(|| {
            std::path::Path::new(&source).with_extension("wasm").to_string_lossy().into_owned()
        });
        if output == source {
            return Err("compile output must differ from source".into());
        }
        Ok(Command::CompileFile {
            link,
            browser,
            source,
            world_wit: world_wit.unwrap(),
            wit_world,
            src_paths,
            exports,
            imports,
            output,
            optimize,
            compile_fuel,
        })
    } else if source.is_none() || world_wit.is_none() {
        // Project mode: no source file, or source without -w/-m
        if source.is_some() && config_path.is_some() {
            return Err(lexopt::Error::Custom(
                "Project mode cannot combine a positional configuration with --config".into(),
            ));
        }
        if world_wit.is_some() || !src_paths.is_empty() || output.is_some() {
            return Err(lexopt::Error::Custom(
                "Project mode takes WIT, source paths and outputs from configuration; -w/--wit, --src and -o/--output require file or namespace mode".into(),
            ));
        }
        if source.is_some() && config_path.is_none() {
            // Treat the positional arg as config path if no -c specified
            config_path = source;
        }
        let project_optimize = if no_optimize {
            Some(None)
        } else {
            optimize.map(Some)
        };
        Ok(Command::CompileProject {
            build,
            link,
            browser,
            check,
            world: world_target,
            config_path,
            optimize: project_optimize,
            compile_fuel,
        })
    } else {
        // Invalid combination
        Err(lexopt::Error::MissingValue {
            option: Some("-o/--output or -m/--main or -w/--wit required".to_string()),
        })
    }
}

/// Only the interactive REPL supports interrupting an input.
fn parse_evaluation(
    parser: &mut lexopt::Parser,
    expr: Option<String>,
    fuel: Option<u64>,
    compile_fuel: Option<u64>,
) -> Result<Command, lexopt::Error> {
    let mut build = None;
    let mut fuel = fuel;
    let mut compile_fuel = compile_fuel;
    while let Some(arg) = parser.next()? {
        match arg {
            Long("fuel") => fuel = Some(parser.value()?.parse()?),
            Long("compile-fuel") => compile_fuel = Some(parser.value()?.parse()?),
            Long("build") if expr.is_none() && build.is_none() => build = Some(parser.value()?.string()?),
            _ => return Err(arg.unexpected()),
        }
    }
    Ok(match expr {
        Some(expr) => Command::Eval { expr, fuel, compile_fuel },
        None => Command::Repl { build, fuel, compile_fuel },
    })
}

fn parse_limits(
    parser: &mut lexopt::Parser,
    mut fuel: Option<u64>,
    mut compile_fuel: Option<u64>,
) -> Result<(Option<u64>, Option<u64>), lexopt::Error> {
    while let Some(arg) = parser.next()? {
        match arg {
            Long("fuel") => fuel = Some(parser.value()?.parse()?),
            Long("compile-fuel") => compile_fuel = Some(parser.value()?.parse()?),
            _ => return Err(arg.unexpected()),
        }
    }
    Ok((fuel, compile_fuel))
}

fn parse_cache(parser: &mut lexopt::Parser) -> Result<Command, lexopt::Error> {
    let action = match parser.next()? {
        None => CacheAction::Info,
        Some(Value(value)) => match value.string()?.as_str() {
            "info" => CacheAction::Info,
            "clean" => CacheAction::Clean,
            other => {
                return Err(lexopt::Error::from(format!(
                    "unknown cache action {other:?}; expected info or clean"
                )))
            }
        },
        Some(arg) => return Err(arg.unexpected()),
    };
    if let Some(arg) = parser.next()? {
        return Err(arg.unexpected());
    }
    Ok(Command::Cache { action })
}

fn parse_analyze(parser: &mut lexopt::Parser) -> Result<Command, lexopt::Error> {
    let mut file = None;
    let mut namespace = None;
    let mut src_paths = Vec::new();
    let mut emit = AnalyzeEmit::Hir;
    let mut index = None;
    let mut main = false;
    let mut world = None;
    let mut pretty = false;
    let mut compile_fuel = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Short('n') | Long("namespace") => namespace = Some(parser.value()?.string()?),
            Long("src") | Long("src-path") => src_paths.push(parser.value()?.string()?),
            Long("main") if !main => main = true,
            Long("index") if index.is_none() => {
                index = Some(match parser.value()?.string()?.as_str() {
                    "json" => true,
                    "edn" => false,
                    _ => return Err("expected --index json|edn".into()),
                });
            }
            Long("emit") => {
                emit = match parser.value()?.string()?.as_str() {
                    "forms" => AnalyzeEmit::Forms,
                    "hir" => AnalyzeEmit::Hir,
                    other => {
                        return Err(lexopt::Error::from(format!(
                            "unknown --emit {other:?}; expected forms or hir"
                        )))
                    }
                }
            }
            Long("pretty") => pretty = true,
            Long("world") if world.is_none() => world = Some(parser.value()?.string()?),
            Long("compile-fuel") => compile_fuel = Some(parser.value()?.parse()?),
            Value(value) if file.is_none() => file = Some(value.string()?),
            _ => return Err(arg.unexpected()),
        }
    }
    if file.is_none() == namespace.is_none() {
        return Err(lexopt::Error::from("analyze takes a FILE or -n NAMESPACE"));
    }
    if index.is_some() && (emit != AnalyzeEmit::Hir || pretty) {
        return Err("--index requires HIR without --pretty".into());
    }
    if main && world.is_some() {
        return Err("--main and --world select different import contexts".into());
    }
    let imports = if main {
        vec![suss_reader::Symbol::namespaced("wasi.cli", "exit-with-code")]
    } else {
        Vec::new()
    };
    Ok(Command::Analyze { index, world, imports, file, namespace, src_paths, emit, pretty, compile_fuel })
}

fn parse_run(parser: &mut lexopt::Parser) -> Result<Command, lexopt::Error> {
    let mut grants = Grants::default();
    let mut http_path = None;
    let mut next = None;
    let mut optimize_enabled = false;
    let mut opt_level = OptLevel::O3;
    let mut build = None;
    let mut component_path: Option<String> = None;
    let mut invoke: Option<String> = None;
    let mut args: Vec<String> = Vec::new();

    while let Some(arg) = parser.next()? {
        match arg {
            Long("build") if component_path.is_none() && build.is_none() => {
                build = Some(parser.value()?.string()?);
            }
            Short('O') | Long("optimize") if component_path.is_none() => {
                optimize_enabled = true;
            }
            Long("opt-level") if component_path.is_none() => {
                let raw = parser.value()?.string()?;
                opt_level = OptLevel::parse(&raw).map_err(lexopt::Error::from)?;
                optimize_enabled = true;
            }
            Long("http") if component_path.is_none() && http_path.is_none() => {
                http_path = Some(parser.value()?.string()?);
            }
            Long("next") if component_path.is_none() && next.is_none() => {
                next = Some(parser.value()?.string()?);
            }
            Long(flag @ ("dir" | "dir-rw")) if component_path.is_none() => {
                let flag = flag.to_owned();
                let value = parser.value()?.string()?;
                let Some((host, guest)) = value.split_once("::") else {
                    return Err(lexopt::Error::Custom(format!("--{flag} expects HOST::/GUEST").into()));
                };
                if host.is_empty() || !guest.starts_with('/') || guest.contains("::")
                    || guest.contains("//") || (guest != "/" && guest.ends_with('/'))
                    || guest.split('/').any(|part| matches!(part, "." | ".."))
                    || grants.directories.iter().any(|grant| grant.guest == guest)
                {
                    return Err(lexopt::Error::Custom(format!("Invalid or duplicate --{flag} mapping {value:?}").into()));
                }
                grants.directories.push(DirectoryGrant {
                    host: host.into(), guest: guest.into(), writable: flag == "dir-rw",
                });
            }
            Long("env") if component_path.is_none() => {
                let name = parser.value()?.string()?;
                if name.is_empty() || name.contains('=') || grants.environment.contains(&name) {
                    return Err(lexopt::Error::Custom(format!("Invalid or duplicate --env name {name:?}").into()));
                }
                grants.environment.push(name);
            }
            Long("allow-loopback") if component_path.is_none() => grants.loopback = true,
            Long("invoke") => {
                invoke = Some(parser.value()?.string()?);
            }
            Value(v) if component_path.is_none() => {
                component_path = Some(v.string()?);
            }
            Value(v) => {
                args.push(v.string()?);
            }
            _ => return Err(arg.unexpected()),
        }
    }

    let component_path = component_path.ok_or_else(|| lexopt::Error::MissingValue {
        option: Some("component path".to_string()),
    })?;

    // Default to "run" (WASI CLI entry point) when --invoke is not specified
    let command_mode = invoke.is_none();
    let invoke = invoke.unwrap_or_else(|| "run".to_string());

    if build.is_some() && http_path.is_some() {
        return Err("--http requires a packaged component, use compose before run".into());
    }
    if next.is_some() && http_path.is_none() {
        return Err(lexopt::Error::Custom("--next requires --http".into()));
    }
    if http_path.is_some() && (!command_mode || !args.is_empty()) {
        return Err(lexopt::Error::Custom("--http does not accept --invoke or guest arguments".into()));
    }
    let optimize = optimize_enabled.then_some(OptimizeConfig {
        level: opt_level,
        closed_world: false,
        merge_sources: false,
    });
    Ok(Command::Run {
        build,
        grants,
        http: http_path.map(|path| HttpRequest { path, next }),
        optimize,
        component_path,
        invoke,
        command_mode,
        args,
    })
}

/// Print help message
pub fn print_help() {
    println!(
        "\
Suss - A Clojure dialect for WASM

USAGE:
    suss [GLOBAL OPTIONS] [OPTIONS] [FILE]
    suss [GLOBAL OPTIONS] <FILE> [--fuel <N>] [--compile-fuel <N>]
    suss compile --target browser -n <NS> [-w <WORLD.wit>] [-o <DIR>]
    suss compile [OPTIONS]                              (project mode)
    suss compile <FILE> -w <WIT> --export <PATH=VAR> -o <OUTPUT.wasm>
    suss compile -n <NS> -w <WORLD.wit> [--src <DIR>]   (namespace mode)
    suss run --build NAME <UNLINKED.wasm> [--invoke FUNCTION] [ARGS...]
    suss run <COMPONENT.wasm> [ARGS...]                  (run CLI command)
    suss run <COMPONENT.wasm> --invoke <FUNC> [ARGS...]  (run specific function)
    suss deps list | why <LIB> | find <NS> | check | outdated
    suss deps lock | update | verify
    suss -A:test test [-n NS] [--var NS/NAME] [--include KEY] [--exclude KEY]
                      [--seed N] [--junit report.xml] [--watch]
    suss compile | check --build NAME
    suss config migrate [--dry-run]
    suss compose APP.wasm --build NAME [--requirements FILE.json] (--plan | -o OUTPUT.wasm)
    suss wit complete --world NAME [PREFIX]
    suss wit inspect <PATH|--package NAME> [--world WORLD] [--namespace NS]
    suss wit bind <PATH|--package NAME> [--world WORLD] [--namespace NS]
                  [--rename WIT-PATH=NS/VAR] [-o EDITOR.edn [--check]]
    suss basis [--contracts-only] [--format edn|json] [-n <NS> | --resource <PATH>]
    suss analyze [--main | --world NAME] [--emit forms|hir] (<FILE> | -n <NS> [--src <DIR>])

OPTIONS:
    -r, repl        Start the REPL (default if no arguments)
        --fuel <N>      Limit evaluation and compilation fuel per input (default: no limit)
        --compile-fuel <N>
                        Override compilation and macro-expansion fuel; evaluation fuel is unchanged
                        Ctrl-C interrupts a running input; fuel does not bound memory
    -m <NS> [ARGS]  Run -main with all remaining arguments as strings
    -e <EXPR>       Evaluate an expression and print the result
        --fuel <N>      Set evaluation and compilation fuel (default: 10000000 to evaluate
                        an expression, no limit for a file, and 1000000000 to compile)
        --compile-fuel <N>
                        Override only the compilation and macro budget
    -h, --help      Print this help message
    -V, --version   Print version information

GLOBAL OPTIONS (before the command):
    -P                  Fetch dependencies only, including selected aliases
    --locked            Require a matching suss.lock.edn
    --offline           Resolve Git dependencies from the local cache only
    -Spath              Print source and resource paths
    -Stree              Show the selected dependency graph
    -Strace             Print dependency selection decisions as EDN
    -Sdescribe          Describe the effective project configuration
    -A:dev:test         Select project aliases for a Suss command
    -X:alias [ns/fn]    Invoke a function with EDN key/value arguments
    -T:alias [ns/fn]    Invoke with tool paths and dependencies
    -M:dev:test         Apply alias main options and pass remaining arguments
    -Sdeps <EDN|FILE>   Overlay project data
    -Srepro             Omit all user configuration
    --clojure-user      Also include ~/.clojure/deps.edn
    --config <FILE>     Select deps.edn or a legacy project before the command
    --build-dir <DIR>   Persistent build directory (default: SUSS_BUILD_DIR, then a
                        project's :suss/build-dir, then target/suss beside the
                        nearest manifest, then the user cache directory)
    --expansion-fuel <N>  Cap compiled macro calls and transport per command or REPL input
    --no-cache          Neither read nor write the build directory (also SUSS_NO_CACHE=1)

COMMANDS:
    compile         Compile Suss source to WASM components
    run             Run a compiled WASM component
    check           Validate project components without writing them (project compile options)
    --allow-build   Authorize suss.build plans or explicit deps prep
    new TEMPLATE GROUP/PROJECT    Create an app, lib, portable, component or browser project
    config import FILE [--world NAME]    Preview foreign settings without writing files
    compatibility -n NS [--test]   Report portable analysis and optional test evidence as JSON
    doctor          Check the pinned WASI worlds against the native host
    cache [info|clean]  Show the build directory and its size, or remove its cached state
    watch --build NAME [--repl]    Rebuild a selected target on input changes
    dev --build NAME [--port N]    Serve a watched browser target locally
    nrepl [--port N] [--build NAME]
                       Start a local compiled nREPL server (loopback only)
    lint --tool clj-kondo|clojure-lsp|cljfmt FILE    Run an installed diagnostic tool
    analyze         Print a file's forms or analysis as EDN (unstable shape)

    analyze - Options:
        --index json|edn     Emit the versioned editor index
        --emit forms|hir     The forms as read, or the analyzer's nodes (default hir)
        -n, --namespace <NS> Analyze a namespace found on the source paths
        --src <DIR>          Source directory (default: project paths, repeatable)
        --pretty             Print on several lines
        --compile-fuel <N>   Set compilation and macro-expansion fuel

    compile - Project mode (reads deps.edn or deps.sus):
        --build <NAME>       Select a named :suss/builds entry in deps.edn
        --world <NAME>       Compile specific world (e.g., :my-app/v1)
        -c, --config <FILE>  Config file path (default: nearest deps.edn or deps.sus)

    compile - Shared options:
        --compile-fuel <N>   Set compilation and macro-expansion fuel (default 1000000000); artifact execution is unchanged
        -O, --optimize       Merge the component's modules and optimize them with Binaryen 133 or later
                             (wasm-opt and wasm-merge, from SUSS_WASM_OPT or PATH); not yet with --main
        --link-report        Print JSON retention paths and fragment sizes to stderr
        --why-kept <NS/VAR>  Filter the report to a qualified Var (repeatable)
        --tree-shake         Link reachable Runtime definitions across namespaces
        --no-tree-shake      Disable source and core pruning
        --keep-var <NS/VAR>  Retain a Runtime Var and its dependencies (repeatable)
        --keep-ns <NS>       Retain every Runtime definition in a namespace (repeatable)
        --no-optimize        Disable Binaryen optimization (overrides the project setting)
        --opt-level <LEVEL>  Binaryen optimization level: O2, O3 (default), or Os (implies --optimize; not yet with --main)
        --merge-sources      Merge application fragments in imported or async browser worlds (implies --optimize)
        --closed-world       Enable Binaryen closed-world passes (--closed-world --type-ssa --gufa --type-refining;
                             implies --optimize; not yet with --main)

    compile - Command mode:
        -m, --main <NS>      Compile -main from a source file or resolve NS on the source paths
        --src <DIR>          Source directory (repeatable, overrides project paths)
        -o, --output <FILE>  Output command component

    compile - File mode (single file compilation):
        -w, --wit <PATH>     WIT file or package directory (including deps)
        --wit-world <WORLD>  Select a world (required if the WIT package is ambiguous)
        --export <PATH=VAR>  Explicit WIT export path to Suss var (repeatable)
        --import <PATH=VAR>  Explicit WIT import path to Runtime var (repeatable)
        --src <DIR>         Source dependency directory (repeatable)
        -o, --output <FILE>  Output WASM file path

    compile - Namespace mode (multi-file with dependency resolution):
        -n, --namespace <NS> Entry namespace (e.g., myapp.core)
        --src, --src-path <DIR>  Source directory (default: project paths, repeatable)
        -w, --wit <PATH>     WIT file or package directory (including deps)
        --wit-world <WORLD>  Select a world
        --export <PATH=VAR>  Explicit WIT export path to Suss var (repeatable)
        --import <PATH=VAR>  Explicit WIT import path to Runtime var (repeatable)
        -o, --output <FILE>  Output WASM file path

    run - Execute a WASM component (grants and flags precede the component path):
        -O, --optimize       Optimize each embedded core module with Binaryen before running (without cross-module
                             merging, unlike `suss compile -O`; cached by digest; not yet with --http)
        --opt-level <LEVEL>  Binaryen optimization level: O2, O3 (default), or Os (implies --optimize)
        --http PATH          Send one local GET to a WASI HTTP handler
        --next SERVICE       Supply a downstream service to HTTP middleware
        --dir HOST::/GUEST   Preopen a read-only directory (repeatable)
        --dir-rw HOST::/GUEST  Preopen a writable directory (repeatable)
        --env NAME           Pass one host environment variable (repeatable)
        --allow-loopback     Permit loopback socket addresses
        --invoke <FUNC>      Function or INTERFACE#FUNCTION to invoke
        [ARGS...]            Scalar parameters; use -- before negative values

EXAMPLES:
    suss                           Start the REPL
    suss -e '(+ 1 2)'              Evaluate an expression
    suss script.sus                Run a file
    suss compile                   Compile every named build, or every world
    suss compile --world :app/v1   Compile a specific world of the project
    suss compile src.sus -w world.wit --export add=app/add -o out.wasm
    suss compile -n myapp.core -w world.wit --export add=myapp.core/add
    suss run app.wasm hello world                   (run CLI command with args)
    suss run out.wasm --invoke add 3 5              (run specific function)
"
    );
}

#[cfg(test)]
mod tests;
