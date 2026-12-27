//! Host boundary for compiled suss.build plans. No shell or arbitrary process operation.
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};
use suss_deps::{Basis, Manifest};
use suss_reader::edn::{self, Value};

fn child(root: &Path, manifest: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .current_dir(root)
        .args(["-Srepro", "--offline", "--no-cache", "--config"])
        .arg(manifest)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("suss {args:?} failed with {status}"));
    }
    Ok(())
}

fn path(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let mut components = relative.components();
    if components.next() != Some(Component::Normal("target".as_ref()))
        || components.clone().next().is_none()
        || !components.all(|v| matches!(v, Component::Normal(_)))
    {
        return Err(format!(
            "build writes require a descendant of target/: {}",
            relative.display()
        ));
    }
    let mut path = root.to_owned();
    for part in relative.components() {
        path.push(part);
        match path.symlink_metadata() {
            Ok(m) if m.is_symlink() => {
                return Err(format!("refusing build symlink {}", path.display()));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => (),
        }
    }
    Ok(path)
}

fn string<'a>(options: &'a Manifest, key: &str) -> Result<&'a str, String> {
    match options.get(&Value::keyword(key)) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s),
        _ => Err(format!("expected string :{key}")),
    }
}

fn name(options: &Manifest, key: &str) -> Result<String, String> {
    let v = options
        .get(&Value::keyword(key))
        .ok_or_else(|| format!("missing :{key}"))?;
    if let Value::Keyword(k) = v {
        Ok(k.to_string().trim_start_matches(':').into())
    } else {
        Err(format!("expected keyword :{key}"))
    }
}

#[cfg(not(target_family = "wasm"))]
fn package(from: &Path, to: &Path) -> Result<(), String> {
    use std::io::Write;
    let data = fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if !wasmparser::Parser::is_component(&data) {
        return Err("package requires a component".into());
    }
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&data)
        .map_err(|e| e.to_string())?;
    let dir = to.parent().ok_or("missing package directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(&data).map_err(|e| e.to_string())?;
    file.persist(to).map_err(|e| e.to_string())?;
    Ok(())
}

fn step(root: &Path, manifest: &Path, opts: &Manifest) -> Result<(), String> {
    match name(opts, "op")?.as_str() {
        "basis" => child(root, manifest, &["basis"]),
        "delete" => {
            let output = path(root, Path::new(string(opts, "path")?))?;
            if output.is_dir() {
                fs::remove_dir_all(output)
            } else {
                fs::remove_file(output)
            }
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(e.to_string())
                }
            })
        }
        "compile" => {
            let build = name(opts, "build")?;
            let flags = crate::args::GlobalFlags {
                repro: true,
                offline: true,
                no_cache: true,
                ..Default::default()
            };
            let (config, _, _) = crate::project::load_config(manifest, &flags, Some(&build), None)?;
            for world in config.worlds.keys() {
                let output = config.output_path(world).map_err(|e| e.to_string())?;
                path(
                    root,
                    output
                        .strip_prefix(root)
                        .map_err(|_| "build output outside project")?,
                )?;
            }
            child(root, manifest, &["compile", "--build", &build])
        }
        "test" => {
            let alias = name(opts, "alias")?;
            child(root, manifest, &[&format!("-A:{alias}"), "test"])
        }
        #[cfg(not(target_family = "wasm"))]
        "package" => {
            let from = path(root, Path::new(string(opts, "from")?))?;
            let to = path(root, Path::new(string(opts, "to")?))?;
            package(&from, &to)
        }
        other => Err(format!(
            "unsupported build operation :{other}, arbitrary processes and network access are denied"
        )),
    }
}

pub fn run(basis: &Basis, source: &str, allowed: bool) -> Result<(), String> {
    if !allowed {
        return Err("build task requires --allow-build before -T or -X".into());
    }
    let manifest = basis
        .manifest
        .as_deref()
        .ok_or("build tasks require a project manifest")?;
    let output = crate::evaluate_source(basis.paths(), source, None, None, None, None, true, None)?;
    let Value::Vector(steps) =
        edn::read_one(&output, &edn::Options::default()).map_err(|e| e.to_string())?
    else {
        return Err("expected a suss.build plan vector".into());
    };
    for (index, operation) in steps.into_iter().enumerate() {
        let Value::Map(opts) = operation else {
            return Err("expected a build operation map".into());
        };
        step(&basis.project_root, manifest, &opts)
            .map_err(|e| format!("build step {} failed: {e}", index + 1))?;
    }
    Ok(())
}

pub fn prep(basis: &Basis, allowed: bool) -> Result<(), String> {
    if !allowed {
        return Err("deps prep requires --allow-build".into());
    }
    let prep = suss_deps::prep::Preparation::read(&basis.data)?.ok_or("missing :deps/prep-lib")?;
    let alias = format!("-T{}", prep.alias);
    child(
        &basis.project_root,
        basis
            .manifest
            .as_deref()
            .ok_or("preparation requires a project manifest")?,
        &["--allow-build", &alias, &prep.function],
    )?;
    prep.verify(&basis.project_root)
}

#[test]
fn reject_unbounded_build_operations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for bad in ["target", "src/lib", "target/../src", "/tmp/test"] {
        assert!(path(root, Path::new(bad)).is_err())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root, root.join("target")).unwrap();
        assert!(path(root, Path::new("target/work")).is_err());
    }
    for op in ["network", "process", "shell"] {
        let opts = suss_deps::parse(&format!("{{:op :{op}}}")).unwrap();
        assert!(
            step(root, &root.join("deps.edn"), &opts)
                .unwrap_err()
                .contains("denied")
        );
    }
}
