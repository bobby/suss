//! Source navigation reads selected forms without loading or running a library.
use super::NativeReplHost;
use std::{collections::BTreeSet, io::Write, path::Path};
use suss_compile::portable::{memory, resolve::locate_source_with_root};
use suss_reader::forms::{Kind, resolve_conditionals};

impl<Out: Write, Err: Write> NativeReplHost<Out, Err> {
    pub(super) fn project_command(
        &mut self,
        command: &str,
        argument: &str,
    ) -> Result<String, String> {
        let (basis, locked) = self.project.as_mut().ok_or("missing project basis")?;
        if command == ":add-libs" {
            if *locked {
                return Err("locked session. Update deps.edn and the lock, then restart".into());
            }
            let candidate = basis.add_libraries(suss_deps::parse(argument)?)?;
            let paths = candidate.paths();
            self.session
                .append_source_paths(&paths[basis.roots.len()..]);
            *basis = candidate;
            return Ok(String::new());
        }
        if command == ":complete" && !argument.contains('/') {
            let mut names = BTreeSet::new();
            for root in basis.paths() {
                if root.is_dir() {
                    namespaces(&root, &root, argument, &mut names)?;
                }
            }
            return Ok(names.into_iter().collect::<Vec<_>>().join("\n"));
        }
        let (namespace, query) = argument
            .split_once('/')
            .ok_or_else(|| format!("{command} expects namespace/name"))?;
        let found =
            locate_source_with_root(namespace, &basis.paths(), 0..0).map_err(|e| e.message)?;
        let origin = basis.origin_at(found.root_index, &found.relative_path)?;
        let path = origin.root.path.join(origin.relative_path);
        let source = memory::read_source(&path).map_err(|e| e.to_string())?;
        let forms = memory::read_forms(&source, None)
            .and_then(resolve_conditionals)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut results = Vec::new();
        for form in forms {
            let Kind::List(items) = &form.kind else {
                continue;
            };
            let [head, name, rest @ ..] = items.as_slice() else {
                continue;
            };
            let (Kind::Symbol(head), Kind::Symbol(name)) = (&head.kind, &name.kind) else {
                continue;
            };
            if !matches!(
                head.name.as_str(),
                "def" | "defn" | "defn-" | "defmacro" | "defonce" | "defprotocol" | "defrecord"
            ) {
                continue;
            }
            let qualified = format!("{namespace}/{}", name.name);
            match command {
                ":complete" if name.name.starts_with(query) => results.push(qualified),
                ":apropos" if name.name.contains(query) => results.push(qualified),
                ":source" | ":doc" if name.name == query => {
                    let line = 1 + source[..form.span.start]
                        .bytes()
                        .filter(|c| *c == b'\n')
                        .count();
                    let revision = origin.root.revision.as_deref().unwrap_or("local");
                    let content = if command == ":source" {
                        source[form.span.clone()].to_owned()
                    } else if let Some(Kind::String(text)) =
                        rest.first().map(|f| &f.kind).filter(|_| rest.len() > 1)
                    {
                        String::from_utf16_lossy(text)
                    } else {
                        "No docstring".into()
                    };
                    results.push(format!(
                        "{qualified} ({}:{line}, {revision})\n{content}",
                        path.display()
                    ));
                }
                _ => (),
            }
        }
        if results.is_empty() && matches!(command, ":source" | ":doc") {
            return Err(format!("no source definition for {argument}"));
        }
        Ok(results.join("\n"))
    }
}

fn namespaces(
    root: &Path,
    dir: &Path,
    prefix: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), String> {
    for item in dir.read_dir().map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let ty = item.file_type().map_err(|e| e.to_string())?;
        let path = item.path();
        if ty.is_dir() {
            namespaces(root, &path, prefix, out)?;
        }
        if !ty.is_file()
            || !matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("sus" | "cljc" | "cljs")
            )
        {
            continue;
        }
        let name = path
            .strip_prefix(root)
            .unwrap()
            .with_extension("")
            .iter()
            .map(|p| p.to_string_lossy().replace('_', "-"))
            .collect::<Vec<_>>()
            .join(".");
        if name.starts_with(prefix) && !name.chars().any(char::is_control) {
            out.insert(name);
        }
    }
    Ok(())
}
