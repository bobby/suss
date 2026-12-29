//! Adapt one native basis to the CLI and existing project compiler.
use crate::args::{Command, GlobalFlags};
use std::path::{Path, PathBuf};
use suss_compile::SussConfig;
use suss_deps::{Basis, Project};
use suss_reader::edn::{self, Value};

use suss_compile::build_cache::inputs;
use suss_deps::{Layers, Manifest};

fn read_layer(path: &Path) -> Result<Manifest, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    inputs::file(path, source.as_bytes());
    suss_deps::parse(&source).map_err(|e| format!("{}: {e}", path.display()))
}

fn user_paths(flags: &GlobalFlags) -> Vec<PathBuf> {
    if flags.repro {
        return Vec::new();
    }
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let mut paths = vec![];
    if flags.clojure_user {
        paths.push(home.join(".clojure/deps.edn"));
    }
    paths.push(home.join(".suss/deps.edn"));
    paths
}

pub fn cache_key(flags: &GlobalFlags) -> String {
    use sha2::{Digest, Sha256};
    let key = format!(
        "{:?}",
        (&flags.aliases, &flags.extra, user_paths(flags), flags.tool)
    );
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

pub(super) fn layered(base: &Path, manifest: Option<&Path>, flags: &GlobalFlags) -> Result<Basis, String> {
    let mut layers = Layers::default();
    for path in user_paths(flags) {
        inputs::probe(&path);
        if path
            .try_exists()
            .map_err(|e| format!("{}: {e}", path.display()))?
        {
            layers.user.push(read_layer(&path)?);
        }
    }
    if let Some(path) = manifest {
        layers.project = read_layer(path)?;
    }
    if flags.tool {
        layers
            .project
            .retain(|key, _| key == &Value::keyword("aliases"));
        layers.project.insert(
            Value::keyword("paths"),
            Value::Vector(vec![Value::String(".".into())]),
        );
    }
    if let Some(extra) = &flags.extra {
        layers.extra = if extra.trim_start().starts_with('{') {
            suss_deps::parse(extra).map_err(|e| format!("-Sdeps: {e}"))?
        } else {
            read_layer(Path::new(extra))?
        };
    }
    let selected = flags
        .aliases
        .iter()
        .map(|a| Value::keyword(a))
        .collect::<Vec<_>>();
    let cache = std::env::var_os("SUSS_GIT_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".suss/git")))
        .map(|directory| suss_deps::git::Cache {
            directory,
            offline: flags.offline,
        });
    let (basis, warnings) =
        Basis::from_layers_with_cache(base, manifest, layers, &selected, cache.as_ref())
            .map_err(|e| format!("{}: {e}", manifest.unwrap_or(base).display()))?;
    for (path, source) in &basis.graph.inputs {
        inputs::file(path, source.as_bytes());
    }
    for root in &basis.roots {
        if let Some(library) = &root.library {
            suss_compile::portable::resolve::name_source_root(root.path.clone(), library.clone());
        }
    }
    for message in warnings {
        eprintln!("Warning: {message}")
    }
    Ok(basis)
}

/// Resolve links and `..` where possible, so that each directory has one name.
fn identity(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        path.components().fold(PathBuf::new(), |mut clean, part| {
            match part {
                std::path::Component::ParentDir => {
                    clean.pop();
                }
                std::path::Component::CurDir => (),
                part => clean.push(part),
            }
            clean
        })
    })
}

/// Record the manifests and source roots of declared local libraries, however
/// deep, so that repairing or retargeting one starts a build.
pub(super) fn record_local_libraries(root: &Path, manifest: &Path, flags: &GlobalFlags) {
    fn collect(value: &Value, base: &Path, found: &mut Vec<PathBuf>) {
        match value {
            Value::Map(entries) => {
                if let Some(Value::String(path)) = entries.get(&Value::keyword("local/root")) {
                    found.push(base.join(path));
                }
                entries.values().for_each(|v| collect(v, base, found));
            }
            Value::Vector(items) => items.iter().for_each(|v| collect(v, base, found)),
            _ => (),
        }
    }
    let mut layers = user_paths(flags);
    layers.push(manifest.into());
    let mut sources: Vec<_> = layers
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect();
    if let Some(extra) = &flags.extra {
        sources.push(match extra.trim_start().starts_with('{') {
            true => extra.clone(),
            false => std::fs::read_to_string(extra).unwrap_or_default(),
        });
    }
    let mut pending: Vec<_> = sources.into_iter().map(|s| (root.to_owned(), s)).collect();
    let mut visited = std::collections::BTreeSet::new();
    while let Some((base, source)) = pending.pop() {
        let Ok(data) = suss_deps::parse(&source) else {
            continue;
        };
        if let Some(Value::Vector(paths)) = data.get(&Value::keyword("paths")) {
            for path in paths {
                if let Value::String(path) = path {
                    inputs::probe(&base.join(path));
                }
            }
        }
        let mut found = Vec::new();
        data.values().for_each(|value| collect(value, &base, &mut found));
        for library in found {
            // Two links to one directory can be retargeted separately.
            inputs::probe(&library);
            if !visited.insert(identity(&library)) {
                continue;
            }
            if library.is_file() {
                inputs::tree(&library);
                continue;
            }
            for name in ["deps.edn", "pom.xml"] {
                inputs::tree(&library.join(name));
            }
            if let Ok(source) = std::fs::read_to_string(library.join("deps.edn")) {
                pending.push((library, source));
            }
        }
    }
}

fn main_mode(basis: &Basis, tail: &[String]) -> Result<Command, String> {
    let mut args = vec![];
    if let Some(opts) = basis.args.get(&Value::keyword("main-opts")) {
        let Value::Vector(opts) = opts else {
            return Err(":main-opts must be a vector of strings".into());
        };
        for arg in opts {
            let Value::String(s) = arg else {
                return Err(":main-opts must contain strings".into());
            };
            args.push(s.clone());
        }
    }
    args.extend_from_slice(tail);
    // -M establishes the launcher boundary. A script owns every remaining
    // argument, even when it spells a Suss command or budget flag.
    if let Some((path, argv)) = args.split_first() {
        if !path.starts_with('-') {
            return Ok(Command::RunFile {
                path: path.clone(),
                argv: Some(argv.to_vec()),
                fuel: None,
                compile_fuel: None,
            });
        }
    }
    let (flags, cmd) = crate::args::parse_invocation(lexopt::Parser::from_args(args))
        .map_err(|e| e.to_string())?;
    if flags != GlobalFlags::default()
        || !matches!(
            cmd,
            Command::Main { .. }
                | Command::Eval { .. }
                | Command::Repl { .. }
                | Command::RunFile { .. }
        )
    {
        return Err("-M expects -m, -e, a script or a REPL invocation".into());
    }
    Ok(cmd)
}

pub(super) fn edn_config(basis: &Basis, mut options: Manifest, path: &Path) -> Result<SussConfig, String> {
    if let Some(Value::Map(worlds)) = options.get_mut(&Value::keyword("worlds")) {
        for value in worlds.values_mut() {
            if let Value::Map(world) = value {
                if let Some(path) = basis.bind_world(world)? {
                    inputs::tree(&path);
                }
            }
        }
    }
    let text = edn::print(&Value::Map(options)).map_err(|e| e.to_string())?;
    let mut config = SussConfig::parse(&text, basis.project_root.clone())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    config.src_paths = basis.paths();
    config.discovery_paths = Some(
        basis
            .roots
            .iter()
            .filter(|root| root.library.is_none())
            .map(|root| root.path.clone())
            .collect(),
    );
    Ok(config)
}

fn resolve(
    project: Project,
    flags: &GlobalFlags,
    build: Option<&str>,
    use_default: bool,
) -> Result<(Basis, Option<SussConfig>, Option<String>), String> {
    let result = match project {
        Project::Defaults(base) => Ok::<_, String>((layered(&base, None, flags)?, None, None)),
        Project::Edn(path) => {
            let basis = layered(
                path.parent().ok_or("missing manifest directory")?,
                Some(&path),
                flags,
            )?;
            let selected = if use_default || build.is_some() {
                basis.select_build(build)?
            } else {
                None
            };
            let options = match &selected {
                Some(name) => basis.project_options(Some(name))?,
                None if use_default => basis.default_options()?,
                None => basis.project_options(None)?,
            };
            let config = edn_config(&basis, options, &path)?;
            Ok((basis, Some(config), selected))
        }
        Project::Legacy(path) => {
            if build.is_some() {
                return Err("--build requires deps.edn".into());
            }
            if flags.tool
                || !flags.aliases.is_empty()
                || flags.extra.is_some()
                || flags.clojure_user
            {
                return Err("Clojure configuration layers require deps.edn instead of a legacy deps.sus project".into());
            }
            let config = SussConfig::load(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !config.deps.is_empty() {
                return Err("Published project dependency loading remains unimplemented; project :deps cannot be ignored".into());
            }
            let basis = Basis::project(&config.base_dir, Some(&path), config.src_paths.clone())?;
            Ok((basis, Some(config), None))
        }
    }?;
    if flags.locked {
        result.0.verify_lock()?;
    }
    Ok(result)
}

// File bytes and lookup probes are tracked by the compiler. This identifies
// the ordered resolution that gave those inputs their library ownership.
fn resolution_key(basis: &Basis) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&(
        "suss",
        &basis.roots,
        &basis.graph.libraries,
        &basis.graph.trace,
    ))
    .map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub struct Composition {
    basis: Basis,
    /// Builds whose output must be checked against its import policy and linked.
    builds: Vec<String>,
}

pub fn runtime_graph(flags: &GlobalFlags, name: &str) -> Result<Composition, String> {
    let project = Project::discover(Path::new("."), flags.config.as_deref().map(Path::new))?;
    let (basis, config, selected) = resolve(project, flags, Some(name), false)?;
    let config = config.ok_or("run --build requires a deps.edn project")?;
    if config.worlds.values().any(|world| world.browser) {
        return Err("run --build requires a native component target".into());
    }
    super::configure_cache(flags, config.build_dir, &basis.project_root);
    Ok(Composition {
        basis,
        builds: vec![selected.ok_or("missing runtime build")?],
    })
}

impl Composition {
    /// Link the single build selected for a run.
    pub fn link(&self, application: Vec<u8>) -> Result<Vec<u8>, String> {
        let name = self.builds.first().ok_or("missing runtime build")?;
        self.link_build(name, application, false)
    }

    /// Reject providers when `--target browser` overrides the builds' targets.
    pub fn check_browser(&self) -> Result<(), String> {
        self.builds
            .iter()
            .try_for_each(|name| self.basis.check_browser_build(name))
    }

    fn link_build(&self, name: &str, application: Vec<u8>, browser: bool) -> Result<Vec<u8>, String> {
        self.basis
            .link_output(name, application, browser)
            .map_err(|e| format!("build {name}: {e}"))
    }
}

pub fn compose_outputs(
    composition: Option<&Composition>,
    config: &SussConfig,
    mut outputs: std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
    if let Some(c) = composition {
        for name in &c.builds {
            let output = format!(":{name}");
            if let Some(bytes) = outputs.get_mut(&output) {
                let browser = config.worlds[&output].browser;
                *bytes = c.link_build(name, std::mem::take(bytes), browser)?;
            }
        }
    }
    Ok(outputs)
}

pub fn load_config(
    path: &Path,
    flags: &GlobalFlags,
    build: Option<&str>,
    world: Option<&str>,
) -> Result<(SussConfig, String, Option<Composition>), String> {
    let project = Project::discover(Path::new("."), Some(path))?;
    let (basis, config, selected) = resolve(project, flags, build, world.is_none())?;
    let config = config.ok_or("missing project configuration")?;
    // A registry tag can select new WIT without changing deps.edn. Its path
    // names the verified content, so include it in the build identity.
    let contracts = config
        .worlds
        .keys()
        .map(|world| config.wit_path(world).map(|path| (world, path)))
        .collect::<Result<std::collections::BTreeMap<_, _>, _>>()
        .map_err(|e| e.to_string())?;
    let resolution = format!(
        "{}:{selected:?}:{contracts:?}",
        resolution_key(&basis)?
    );
    // Without --world, a deps.edn project's outputs are its named builds.
    let mut builds = Vec::new();
    if world.is_none() {
        for output in config.worlds.keys() {
            let name = output.trim_start_matches(':');
            if !basis.has_build(name)? {
                continue;
            }
            let path = config.output_path(output).map_err(|e| e.to_string())?;
            basis.guard_output(name, &path, &[])?;
            if basis.needs_composition(name)? {
                builds.push(name.to_owned());
            }
        }
    }
    let composition = (!builds.is_empty()).then_some(Composition { basis, builds });
    Ok((config, resolution, composition))
}

pub fn prepare(flags: &GlobalFlags, cmd: &mut Command) -> Result<(Vec<PathBuf>, String, Option<Basis>), String> {
    let explicit = flags.config.as_deref();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    match cmd {
        Command::Compatibility(request) => {
            let basis = Project::discover(&cwd, explicit.map(Path::new))
                .and_then(|project| resolve(project, flags, None, false))
                .map(|(basis, _, _)| basis);
            request.run(basis)?;
            return Ok(Default::default());
        }
        Command::New { template, name } => {
            let dir = suss_deps::templates::create(&cwd, template, name)?;
            println!("Created {}", dir.display());
            return Ok(Default::default());
        }
        Command::Import { path, world } => {
            let (edn, notes) = suss_deps::importer::preview(Path::new(path), world.as_deref())
                .map_err(|e|format!("{path}: {e}"))?;
            for note in notes { eprintln!("{note}"); }
            println!("{edn}");
            return Ok(Default::default());
        }
        Command::Migrate { dry_run } => {
            let path = match Project::discover(&cwd, explicit.map(Path::new))? {
                Project::Defaults(_) => return Err("no legacy deps.sus project found".into()),
                Project::Legacy(path) => path,
                Project::Edn(path) if explicit.is_none() => path.with_file_name("deps.sus"),
                Project::Edn(_) => {
                    return Err("migration expects a legacy deps.sus manifest".into());
                }
            };
            let source =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            SussConfig::parse(
                &source,
                path.parent().ok_or("missing project directory")?.to_owned(),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
            print!(
                "{}",
                suss_deps::migration::migrate(&path, &source, *dry_run)?
            );
            return Ok(Default::default());
        }
        Command::CompileProject { config_path, .. } => {
            if explicit.is_some() && config_path.is_some() {
                return Err("project configuration specified twice".into());
            }
            let project =
                Project::discover(&cwd, config_path.as_deref().or(explicit).map(Path::new))?;
            let path = match project {
                Project::Edn(p) | Project::Legacy(p) => p,
                Project::Defaults(_) => return Err("No deps.edn or deps.sus project found".into()),
            };
            *config_path = Some(
                path.into_os_string()
                    .into_string()
                    .map_err(|_| "non-UTF8 project path")?,
            );
            return Ok(Default::default());
        }
        Command::Watch(_) | Command::Help
        | Command::Version
        | Command::Doctor
        | Command::Run { .. }
        | Command::Cache { .. } => return Ok(Default::default()),
        _ => (),
    }
    let project = Project::discover(&cwd, explicit.map(Path::new))?;
    // Inspection and binding generation must work before the project has
    // implementations for all exports, or a working provider installation.
    if let (
        Project::Edn(path),
        Command::Deps(
            action @ (crate::args::DependencyAction::Wit(_)
            | crate::args::DependencyAction::Compose(_)
            | crate::args::DependencyAction::Lock
            | crate::args::DependencyAction::Update
            | crate::args::DependencyAction::Verify
            | crate::args::DependencyAction::Prefetch),
        ),
    ) = (&project, &*cmd)
    {
        let basis = layered(
            path.parent().ok_or("missing manifest directory")?,
            Some(path),
            flags,
        )?;
        if flags.locked {
            basis.verify_lock()?;
        }
        inspect(&basis, action, flags.offline)?;
        return Ok(Default::default());
    }
    let exec = matches!(cmd, Command::ExecMode(_));
    // Identify a build task before checking a lock that cannot describe it.
    let unlocked = GlobalFlags {
        locked: flags.locked && !exec,
        ..flags.clone()
    };
    let (mut basis, config, _) = resolve(project, &unlocked, None, false)?;
    if let Command::ExecMode(args) = cmd {
        let source = suss_deps::exec::invocation(&basis.args, args)?;
        if basis.args.get(&Value::keyword("suss/build-task")) == Some(&Value::Bool(true)) {
            // One lock describes one alias selection. The steps select others.
            if flags.locked {
                return Err("build tasks do not apply --locked to their steps, run suss --locked -P for the project first and start the task without --locked".into());
            }
            crate::build_tasks::run(&basis, &source, flags.allow_build)?;
            *cmd = Command::Deps(crate::args::DependencyAction::Prefetch);
            return Ok(Default::default());
        }
        if flags.locked {
            basis.verify_lock()?;
        }
        *cmd = Command::Invoke(source);
    }
    if let Command::MainMode(args) = cmd {
        *cmd = main_mode(&basis, args)?;
    }
    let mut bindings = Vec::new();
    if let Command::Analyze { world, imports, .. } = cmd && imports.is_empty() {
        let worlds = config.as_ref().map(|c| &c.worlds);
        let selected = match world {
            Some(name) => Some(
                worlds
                    .and_then(|ws| {
                        ws.iter()
                            .find(|(key, _)| {
                                key.trim_start_matches(':') == name.trim_start_matches(':')
                            })
                            .map(|(_, world)| world)
                    })
                    .ok_or_else(|| format!("unknown analysis world {name}"))?,
            ),
            None => worlds
                .filter(|ws| ws.len() == 1)
                .and_then(|ws| ws.values().next()),
        };
        if let Some(selected) = selected {
            for (path, var) in &selected.imports {
                bindings.push(serde_json::json!({
                    "namespace": var.namespace, "name": var.name, "import": path,
                    "wit": basis.project_root.join(&selected.wit), "world": selected.wit_world,
                }));
            }
            imports.extend(selected.imports.iter().map(|(_, var)| var.clone()));
        }
    }
    super::configure_cache(flags, config.and_then(|c| c.build_dir), &basis.project_root);
    match cmd {
        Command::Analyze { src_paths, .. }
        | Command::CompileMain { src_paths, .. }
        | Command::CompileNamespace { src_paths, .. }
        | Command::CompileFile { src_paths, .. } => {
            if !src_paths.is_empty() {
                basis.replace_paths(src_paths.iter().map(|s| cwd.join(s)).collect())?;
            }
        }
        Command::Test(request) => {
            if let Some(name) = &request.build {
                request.graph = Some(crate::live::Graph::resolve(&basis, name)?.into());
            }
            request.roots = basis
                .roots
                .iter()
                .filter(|r| r.library.is_none())
                .map(|r| r.path.clone())
                .collect();
        }
        Command::Deps(crate::args::DependencyAction::Prep) => crate::build_tasks::prep(&basis, flags.allow_build)?,
        Command::Deps(action) => inspect(&basis, action, flags.offline)?,
        Command::Basis {
            contracts_only,
            json,
            namespace,
            resource,
        } => {
            let source = namespace
                .as_ref()
                .map(|ns| {
                    let located = suss_compile::portable::resolve::locate_source_with_root(
                        ns,
                        &basis.paths(),
                        0..0,
                    )
                    .map_err(|e| e.message)?;
                    basis.origin_at(located.root_index, &located.relative_path)
                })
                .transpose()?;
            let source = match resource {
                Some(name) => Some(basis.resource(Path::new(name))?),
                None => source,
            };
            println!(
                "{}",
                basis.render_with_contracts(source.as_ref(), *json, *contracts_only)?
            );
        }
        _ => (),
    }
    match cmd {
        Command::Analyze { index: Some(json), imports, file, namespace, compile_fuel, .. } =>
            crate::editor::index(&basis, file.as_deref(), namespace.as_deref(), *compile_fuel, imports, bindings, *json)?,
        Command::Lint { tool, file } => crate::editor::lint(&basis, tool, file)?,
        _ => (),
    }
    Ok((basis.paths(), resolution_key(&basis)?, matches!(cmd, Command::Repl { .. } | Command::Nrepl { .. } | Command::Eval { .. }).then_some(basis)))
}

fn inspect(
    basis: &Basis,
    action: &crate::args::DependencyAction,
    offline: bool,
) -> Result<(), String> {
    use crate::args::DependencyAction::*;
    let graph = &basis.graph;
    let summary = |lib: &str| {
        let Some(entry) = graph.libraries.get(lib) else {
            let requested = graph.trace.iter()
                .filter(|edge| edge.library == lib && edge.reason == "platform-provided")
                .filter_map(|edge| edge.revision.as_deref())
                .collect::<std::collections::BTreeSet<_>>();
            return format!("{lib} platform-provided (requested {})",
                requested.into_iter().collect::<Vec<_>>().join(", "));
        };
        let mut line = format!(
            "{lib} {}",
            entry
                .revision
                .clone()
                .unwrap_or_else(|| entry.root.display().to_string())
        );
        for (label, value) in [
            ("", entry.url.clone()),
            (":git/tag ", entry.tag.clone()),
            (
                ":deps/root ",
                entry.deps_root.as_ref().map(|p| p.display().to_string()),
            ),
        ] {
            if let Some(value) = value {
                line.push_str(&format!(" {label}{value}"));
            }
        }
        if !entry.usable() {
            line.push_str(" (no portable source)");
        }
        line
    };
    match action {
        Wit(request) => request.run(basis)?,
        Compose(request) => request.run(basis)?,
        Prep => return Err("preparation requires explicit launch".into()),
        Prefetch => basis.prefetch_artifacts()?,
        Lock => basis.write_lock(false)?,
        Update => basis.write_lock(true)?,
        Verify => basis.verify_lock()?,
        Check => {
            basis.check_dependencies()?;
            basis.contracts(false)?;
            for (tag, reader) in basis.data_readers()? {
                suss_compile::portable::resolve::locate_source_with_root(&reader.namespace,&basis.paths(),0..0)
                    .map_err(|e|format!("{}: unsupported reader {} for #{tag}: {e}",reader.manifest.display(),reader.handler))?;
            }
            println!("Checked {} dependencies", graph.libraries.len());
            for (name, entry) in graph.libraries.iter().filter(|(_, entry)| !entry.usable()) {
                println!("{name} has no portable source. Suss code cannot require it.");
                for skipped in &entry.skipped {
                    println!("  skipped {skipped}");
                }
            }
        }
        Outdated => {
            if offline {
                return Err("deps outdated requires remote access, remove --offline".into());
            }
            for (name, entry) in &graph.libraries {
                match entry.remote_head().map_err(|e| format!("{name}: {e}"))? {
                    None => println!("{name} local"),
                    Some(head) if entry.revision.as_ref() == Some(&head) => {
                        println!("{name} current {head}")
                    }
                    Some(head) => println!("{} differs from remote HEAD {head}", summary(name)),
                }
            }
        }
        Path => println!(
            "{}",
            std::env::join_paths(basis.paths())
                .map_err(|e| e.to_string())?
                .to_string_lossy()
        ),
        Describe => println!("{}", basis.render(None, false)?),
        Find(ns) => {
            let located =
                suss_compile::portable::resolve::locate_source_with_root(ns, &basis.paths(), 0..0)
                    .map_err(|e| e.message)?;
            let source = basis.origin_at(located.root_index, &located.relative_path)?;
            println!("{}", edn::to_string(&source).map_err(|e| e.to_string())?);
        }
        Trace => println!(
            "{}",
            edn::to_string(&graph.trace).map_err(|e| e.to_string())?
        ),
        List => {
            for lib in graph.libraries.keys() {
                println!("{}", summary(lib))
            }
        }
        Tree | Why(_) => {
            let selected = graph
                .trace
                .iter()
                .filter(|edge| !matches!(edge.reason, "excluded" | "older-version" | "use-top"));
            if let Why(target) = action {
                let edge = selected
                    .into_iter()
                    .find(|edge| &edge.library == target)
                    .ok_or_else(|| format!("no selected dependency {target}"))?;
                println!("{}\n{}", edge.path.join(" -> "), summary(target));
            } else {
                let paths = selected
                    .map(|edge| &edge.path)
                    .collect::<std::collections::BTreeSet<_>>();
                for path in paths {
                    if let Some(child) = path.last() {
                        println!("{}{}", "  ".repeat(path.len() - 1), summary(child));
                    }
                }
            }
        }
    }
    Ok(())
}

// Link-only inputs never belong to source acquisition or compiled unit keys.
// Explicit keep roots are part of the separate `link` request field.
#[derive(Default)]
pub struct Retention<'a> {
    pub tree_shake: bool,
    pub vars: std::collections::BTreeSet<&'a str>,
    pub namespaces: std::collections::BTreeSet<&'a str>,
}

impl Retention<'_> {
    pub fn key(&self) -> String {
        serde_json::to_string(&(self.tree_shake, &self.vars, &self.namespaces))
            .expect("boolean and string sets are serializable")
    }
}

#[test]
fn final_link_identity_separates_retention_from_resolution() {
    let basis = Basis::project(Path::new("."), None, vec![]).unwrap();
    let units = resolution_key(&basis).unwrap();
    let request = |policy: &Retention| {
        super::compile_request(&[
            ("resolution", resolution_key(&basis).unwrap()),
            ("retention", policy.key()),
        ])
    };
    let mut policy = Retention {
        tree_shake: true,
        vars: ["a/x", "b/y"].into(),
        namespaces: ["c", "d"].into(),
    };
    let original = request(&policy);
    policy.vars = ["b/y", "a/x", "b/y"].into();
    policy.namespaces = ["d", "c"].into();
    assert_eq!(request(&policy), original);
    policy.vars.remove("a/x");
    assert_ne!(request(&policy), original);
    policy.vars.insert("a/x");
    policy.namespaces.insert("e");
    assert_ne!(request(&policy), original);
    policy.namespaces.remove("e");
    policy.tree_shake = false;
    assert_ne!(request(&policy), original);
    assert_eq!(resolution_key(&basis).unwrap(), units);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_shaking_is_local_to_the_selected_build() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deps.edn");
        std::fs::write(
            &path,
            r#"{:paths ["src"]
            :aliases {:debug {:suss/builds {:small {:keep-vars [debug/inspect]}}}}
            :suss/worlds {:api {:namespace app :wit "app.wit"}}
            :suss/builds {:small {:world :api :output "small.wasm" :tree-shake true
                                  :keep-vars [hooks/f hooks/f] :keep-namespaces #{plugins}}
                          :full {:world :api :output "full.wasm" :tree-shake false}}}"#,
        )
        .unwrap();
        let mut flags = GlobalFlags::default();
        flags.repro = true;
        let (config, _, _) = load_config(&path, &flags, None, None).unwrap();
        let small = &config.worlds[":small"].link;
        let full = &config.worlds[":full"].link;
        assert_eq!(small.keep_vars.len(), 1);
        assert!(small.keep_vars.contains("hooks/f"));
        assert!(small.keep_namespaces.contains("plugins"));
        assert!(small.enabled());
        assert!(!full.enabled());
        assert!(full.keep_vars.is_empty());
        assert!(full.with_overrides(small).enabled());
        assert!(small.with_overrides(full).keep_vars.is_empty());
        flags.aliases.push("debug".into());
        let (debug, _, _) = load_config(&path, &flags, None, None).unwrap();
        let active = &debug.worlds[":small"].link;
        assert!(active.keep_vars.contains("debug/inspect"));
        assert!(!active.keep_vars.contains("hooks/f"));
        assert!(active.keep_namespaces.contains("plugins"));
        assert!(!debug.worlds[":full"].link.enabled());
    }
}
