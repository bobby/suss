//! Adapt one native basis to the CLI and existing project compiler.
use crate::args::{Command, GlobalFlags};
use std::path::{Path, PathBuf};
use suss_compile::SussConfig;
use suss_deps::{Basis, Project};
use suss_reader::edn::{self, Value};

fn resolve(project: Project) -> Result<(Basis, Option<SussConfig>), String> {
    match project {
        Project::Defaults(base) => Ok((Basis::project(&base, None, vec![base.join("src")])?, None)),
        Project::Edn(path) => {
            let source =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            suss_compile::build_cache::inputs::file(&path, source.as_bytes());
            let basis =
                Basis::from_edn(&path, &source).map_err(|e| format!("{}: {e}", path.display()))?;
            let options = ["worlds", "build-dir", "optimize"]
                .into_iter()
                .filter_map(|key| {
                    basis
                        .data
                        .get(&Value::keyword(&format!("suss/{key}")))
                        .map(|v| (Value::keyword(key), v.clone()))
                })
                .collect();
            let text = edn::print(&Value::Map(options)).map_err(|e| e.to_string())?;
            let mut config = SussConfig::parse(&text, basis.project_root.clone())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            config.src_paths = basis.paths();
            Ok((basis, Some(config)))
        }
        Project::Legacy(path) => {
            let config = SussConfig::load(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !config.deps.is_empty() {
                return Err("Published project dependency loading remains unimplemented; project :deps cannot be ignored".into());
            }
            let basis = Basis::project(&config.base_dir, Some(&path), config.src_paths.clone())?;
            Ok((basis, Some(config)))
        }
    }
}

pub fn load_config(path: &Path) -> Result<SussConfig, String> {
    let project = Project::discover(Path::new("."), Some(path))?;
    resolve(project)?
        .1
        .ok_or("missing project configuration".into())
}

pub fn prepare(flags: &GlobalFlags, cmd: &mut Command) -> Result<Vec<PathBuf>, String> {
    let explicit = flags.config.as_deref();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    match cmd {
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
            return Ok(vec![]);
        }
        Command::Help
        | Command::Version
        | Command::Doctor
        | Command::Run { .. }
        | Command::Cache { .. } => return Ok(vec![]),
        _ => (),
    }
    let project = Project::discover(&cwd, explicit.map(Path::new))?;
    let (mut basis, config) = resolve(project)?;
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
        Command::Basis { json, namespace } => {
            let source = namespace
                .as_ref()
                .map(|ns| {
                    let path =
                        suss_compile::portable::resolve::locate_source(ns, &basis.paths(), 0..0)
                            .map_err(|e| e.message)?;
                    basis.origin(&path)
                })
                .transpose()?;
            println!("{}", basis.render(source.as_ref(), *json)?);
        }
        _ => (),
    }
    Ok(basis.paths())
}
