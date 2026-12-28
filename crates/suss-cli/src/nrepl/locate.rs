//! Definitions and completions as editors request them: relative to a
//! namespace, through its aliases, and across generated WIT bindings.
use super::{Basis, Value, json};
use crate::repl_sources::{core, definitions, lookup, requires};
use std::{collections::BTreeMap, fs, path::Path};

/// `alias/name`, a referred name or a local name as `namespace/name`.
pub(super) fn qualify(basis: &Basis, ns: &str, symbol: &str) -> String {
    let (aliases, referred) = requires(basis, ns).unwrap_or_default();
    match symbol.split_once('/') {
        Some((prefix, name)) if !name.is_empty() => {
            let target = aliases.get(prefix).map_or(prefix, String::as_str);
            format!("{target}/{name}")
        }
        _ => {
            let own =
                || definitions(basis, ns).is_ok_and(|all| all.iter().any(|d| d.name == symbol));
            let target = match referred.get(symbol) {
                Some(target) => target,
                None if core().iter().any(|d| d.name == symbol) && !own() => "suss.core",
                None => ns,
            };
            format!("{target}/{symbol}")
        }
    }
}

/// The declaration's file and line. A package directory holds several files.
fn wit_position(path: &Path, declaration: &str) -> Option<(String, usize)> {
    let member = declaration.rsplit([']', '.']).next()?;
    let mut files = if path.is_dir() {
        let entries = fs::read_dir(path).ok()?.flatten().map(|e| e.path());
        entries
            .filter(|p| p.extension().is_some_and(|e| e == "wit"))
            .collect()
    } else {
        vec![path.to_owned()]
    };
    files.sort();
    files.into_iter().find_map(|file| {
        let text = fs::read_to_string(&file).ok()?;
        let line = text.lines().position(|line| {
            line.match_indices(member).any(|(at, _)| {
                let boundary = |c: char| !(c.is_alphanumeric() || matches!(c, '-' | '%' | '/'));
                line[..at].chars().next_back().is_none_or(boundary)
                    && line[at + member.len()..]
                        .trim_start()
                        .starts_with([':', '('])
                    && !line[..at].contains("//")
            })
        })?;
        Some((file.to_str()?.to_owned(), line + 1))
    })
}

/// Editors parse `file` as a Java-style URL (file:/path), as cider-nrepl returns.
fn file_url(path: &str) -> String {
    let mut url = String::from("file:");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(byte.into());
        } else {
            url += &format!("%{byte:02X}");
        }
    }
    url
}

pub(super) fn info(basis: &Basis, qualified: &str) -> Result<Value, String> {
    let (ns, name) = qualified
        .split_once('/')
        .ok_or("expected qualified symbol")?;
    let missing = match definitions(basis, ns) {
        Ok(found) => match found.into_iter().find(|d| d.name == name) {
            Some(d) => {
                let mut info = json!({"ns":ns,"name":name,
                    "doc":d.doc.unwrap_or_default(),"suss/revision":d.revision});
                // Bundled sources have no file for an editor to open.
                if info["suss/revision"] != "bundled" {
                    info["file"] = json!(file_url(&d.path.to_string_lossy()));
                    info["line"] = json!(d.line);
                    info["column"] = json!(d.column);
                }
                if !d.arguments.is_empty() {
                    info["arglists-str"] = json!(d.arguments.join("\n"));
                }
                return Ok(info);
            }
            None => format!("no source definition for {qualified}"),
        },
        Err(error) => error,
    };
    for (path, d) in basis.generated_imports()? {
        if d.var != qualified {
            continue;
        }
        let parameters: Vec<_> = d.parameters.iter().map(|(n, _)| n.as_str()).collect();
        let types: Vec<_> = d
            .parameters
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect();
        let mut doc = format!("WIT {}: func({})", d.declaration, types.join(", "));
        if let Some(result) = &d.result {
            doc += &format!(" -> {result}");
        }
        if let Some(text) = &d.docs {
            doc += &format!("\n{text}");
        }
        let mut info = json!({"ns":ns,"name":name,"doc":doc,
            "arglists-str":format!("[{}]", parameters.join(" "))});
        if let Some((file, line)) = wit_position(&path, &d.declaration) {
            info["file"] = json!(file_url(&file));
            info["line"] = json!(line);
            info["column"] = json!(1);
        }
        return Ok(info);
    }
    Err(missing)
}

pub(super) fn completions(basis: &Basis, ns: &str, prefix: &str) -> Result<Vec<Value>, String> {
    let (aliases, referred) = requires(basis, ns).unwrap_or_default();
    // Keyed by the text to insert, so overlapping sources agree on one entry.
    let mut found = BTreeMap::new();
    let mut variable = |candidate: String, owner: &str| {
        found.insert(
            candidate.clone(),
            json!({"candidate":candidate,"type":"var","ns":owner}),
        );
    };
    let (written, target, partial) = match prefix.split_once('/') {
        Some((written, partial)) => {
            let target = aliases.get(written).map_or(written, String::as_str);
            (format!("{written}/"), target, partial)
        }
        None => (String::new(), ns, prefix),
    };
    for d in definitions(basis, target).unwrap_or_default() {
        if d.name.starts_with(partial) {
            variable(format!("{written}{}", d.name), target);
        }
    }
    for (_, d) in basis.generated_imports()? {
        if let Some((owner, name)) = d.var.split_once('/') {
            if owner == target && name.starts_with(partial) {
                variable(format!("{written}{name}"), target);
            }
        }
    }
    if written.is_empty() {
        for d in core()
            .iter()
            .filter(|d| !prefix.is_empty() && d.name.starts_with(prefix))
        {
            variable(d.name.clone(), "suss.core");
        }
        for (name, owner) in &referred {
            if name.starts_with(prefix) {
                variable(name.clone(), owner);
            }
        }
        for alias in aliases.keys().filter(|a| a.starts_with(prefix)) {
            found.insert(alias.clone(), json!({"candidate":alias,"type":"namespace"}));
        }
        for name in lookup(basis, ":complete", prefix)?.lines() {
            found.insert(name.into(), json!({"candidate":name,"type":"namespace"}));
        }
    }
    Ok(found.into_values().collect())
}
