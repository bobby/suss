//! Watch the compiler's actual reads, including failed probes. Keep a reusable
//! entry component separate from the provider graph and the published output.
mod server;
use crate::{args::GlobalFlags, browser, project};
use lexopt::prelude::*;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use suss_compile::build_cache::{
    self,
    inputs::{self, Recorded},
};
use suss_deps::{Basis, Project};
use suss_reader::edn::Value as Edn;

#[derive(Debug)]
pub struct Request {
    build: String,
    serve: Option<u16>,
    repl: bool,
    fuel: Option<u64>,
}

pub fn parse(parser: &mut lexopt::Parser, dev: bool) -> Result<Request, lexopt::Error> {
    let (mut build, mut port, mut repl, mut fuel) = (None, None, false, None);
    while let Some(arg) = parser.next()? {
        match arg {
            Long("build") if build.is_none() => build = Some(parser.value()?.string()?),
            Long("port") if dev && port.is_none() => port = Some(parser.value()?.parse()?),
            Long("repl") => repl = true,
            Long("compile-fuel") if fuel.is_none() => fuel = Some(parser.value()?.parse()?),
            other => return Err(other.unexpected()),
        }
    }
    Ok(Request {
        build: build.ok_or("watch requires --build NAME")?,
        serve: dev.then_some(port.unwrap_or(0)),
        repl,
        fuel,
    })
}

pub fn poll() {
    std::thread::sleep(Duration::from_millis(750));
}
pub fn unchanged(inputs: &Recorded) -> bool {
    inputs.changed().is_none()
}

#[derive(Default)]
struct State {
    deps: Recorded,
    resolved: bool,
    live: bool,
    code: Recorded,
    compiled: Option<(String, Vec<u8>)>,
    published: Option<(PathBuf, Vec<u8>)>,
}

fn local_files(basis: &Basis) {
    for path in basis.wit_paths().unwrap_or_default() {
        inputs::tree(&path);
    }
    for data in [&basis.data, &basis.args] {
        for name in ["suss/components", "suss/wit", "suss/worlds", "suss/builds"] {
            let Some(Edn::Map(entries)) = data.get(&Edn::keyword(name)) else {
                continue;
            };
            for value in entries.values() {
                if let Edn::Map(coord) = value {
                    let key = if matches!(name, "suss/components" | "suss/wit") {
                        "local/root"
                    } else {
                        "wit"
                    };
                    if let Some(Edn::String(path)) = coord.get(&Edn::keyword(key)) {
                        let path = basis.project_root.join(path);
                        if name == "suss/components" {
                            inputs::probe(&path);
                            if let Ok(bytes) = fs::read(&path) {
                                inputs::file(&path, &bytes);
                            }
                        } else {
                            inputs::tree(&path);
                        }
                    }
                }
            }
        }
    }
}

impl State {
    fn refresh(
        &mut self,
        path: &Path,
        flags: &GlobalFlags,
        request: &Request,
    ) -> Result<Option<browser::Files>, String> {
        let name = request.build.trim_start_matches(':');
        let root = path.parent().ok_or("missing manifest parent")?;
        let (result, dependencies) = inputs::record(|| {
            inputs::probe(path);
            if let Some(extra) = flags
                .extra
                .as_deref()
                .filter(|s| !s.trim_start().starts_with('{'))
            {
                inputs::probe(Path::new(extra));
            }
            inputs::tree(&root.join("suss.lock.edn"));
            // A resolved basis names only real directories, and a failed one
            // names none. Record the paths as written, including links.
            project::record_local_libraries(root, path, flags);
            let basis = project::layered(root, Some(path), flags)?;
            local_files(&basis);
            if flags.locked {
                basis.verify_lock()?;
            }
            let config = project::edn_config(&basis, basis.project_options(Some(name))?, path)?;
            Ok::<_, String>((basis, config))
        });
        self.deps = dependencies;
        self.resolved = false;
        let (basis, config) = result?;
        let (key, world) = config.worlds.iter().next().ok_or("empty build")?;
        if config.worlds.len() != 1 {
            return Err("watch requires one named world".into());
        }
        if request.serve.is_some() && !world.browser {
            return Err("dev requires a browser target".into());
        }
        let output = config.output_path(key).map_err(|e| e.to_string())?;
        basis.guard_output(name, &output, &[])?;
        crate::configure_cache(flags, config.build_dir.clone(), root);
        let policy = crate::core_policy()?;
        let fingerprint = format!("{config:?} {policy:?} {:?}", request.fuel);
        self.resolved = true;
        if self
            .compiled
            .as_ref()
            .is_none_or(|(old, _)| old != &fingerprint)
            || !unchanged(&self.code)
        {
            self.compiled = None;
            let (result, observations) = inputs::record(|| {
                inputs::tree(&root.join(&world.wit));
                suss_cli::portable_project::compile_project_with_core_policy(
                    &config,
                    None,
                    request.fuel,
                    None,
                    policy,
                )
            });
            self.code = observations;
            let bytes = result?.remove(key).ok_or("missing selected output")?;
            self.compiled = Some((fingerprint, bytes));
            eprintln!("Compiled {name}");
        } else {
            eprintln!("Reused {name} compilation");
        }
        let entry = &self.compiled.as_ref().unwrap().1;
        self.live = !world.browser && basis.needs_composition(name)?;
        let bytes = if basis.needs_composition(name)? {
            let bytes = basis.link_output(name, entry.clone(), world.browser)?;
            eprintln!("Linked {name}");
            bytes
        } else {
            entry.clone()
        };
        let same = self
            .published
            .as_ref()
            .is_some_and(|(old, prior)| old == &output && prior == &bytes);
        if same {
            return Ok(None);
        }
        let mut assets = BTreeMap::new();
        if world.browser {
            let files = browser::prepare(&output, &bytes)?;
            if request.serve.is_some() {
                assets = files.clone();
                server::add_sources(&mut assets, &config.src_paths, &world.exports)?;
            }
            browser::write_package(&output, files)?;
        } else {
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            build_cache::write_output(&output, &bytes).map_err(|e| e.to_string())?;
        }
        eprintln!("Published {name} -> {}", output.display());
        self.published = Some((output, bytes));
        Ok(Some(assets))
    }
}

/// Ctrl-C reaches every process of the terminal. The REPL clears its input or
/// stops its evaluation, and the watcher carries on until the REPL exits.
#[cfg(unix)]
fn leave_interrupts_to_repl() -> Result<(), String> {
    use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
    let ignore = SigAction::new(SigHandler::SigIgn, SaFlags::empty(), SigSet::empty());
    // SAFETY: ignoring a signal installs no handler code.
    unsafe { sigaction(Signal::SIGINT, &ignore) }
        .map(drop)
        .map_err(|e| e.to_string())
}

pub fn run(flags: &GlobalFlags, request: Request) -> Result<(), String> {
    let Project::Edn(path) =
        Project::discover(Path::new("."), flags.config.as_deref().map(Path::new))?
    else {
        return Err("watch requires deps.edn".into());
    };
    let site = request.serve.map(server::start).transpose()?;
    let mut state = State::default();
    let mut child = None::<std::process::Child>;
    loop {
        let result = state.refresh(&path, flags, &request);
        if let Err(error) = &result {
            eprintln!("Build failed: {error}");
        }
        if let Some(site) = &site {
            server::publish(site, result);
        }
        if request.repl && child.is_none() && state.published.is_some() {
            // Keep one terminal session alive across rebuilds. It follows the
            // user's explicit reload commands, never replaying previous input.
            let mut cmd =
                std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
            cmd.arg("--config").arg(&path);
            for (on, opt) in [
                (flags.locked, "--locked"),
                (flags.offline, "--offline"),
                (flags.repro, "-Srepro"),
                (flags.clojure_user, "--clojure-user"),
            ] {
                if on {
                    cmd.arg(opt);
                }
            }
            if let Some(extra) = &flags.extra {
                cmd.arg("-Sdeps").arg(extra);
            }
            if let Some(directory) = &flags.build_dir {
                cmd.arg("--build-dir").arg(directory);
            }
            if flags.no_cache {
                cmd.arg("--no-cache");
            }
            if let Some(fuel) = flags.expansion_fuel {
                cmd.arg("--expansion-fuel").arg(fuel.to_string());
            }
            for alias in &flags.aliases {
                cmd.arg(format!("-A:{alias}"));
            }
            cmd.arg("repl");
            if state.live {
                cmd.arg("--build").arg(&request.build);
            }
            child = Some(cmd.spawn().map_err(|e| e.to_string())?);
            #[cfg(unix)]
            leave_interrupts_to_repl()?;
        }
        loop {
            poll();
            if let Some(repl) = &mut child {
                if repl.try_wait().map_err(|e| e.to_string())?.is_some() {
                    return Ok(());
                }
            }
            if !unchanged(&state.deps) || (state.resolved && !unchanged(&state.code)) {
                break;
            }
        }
    }
}
