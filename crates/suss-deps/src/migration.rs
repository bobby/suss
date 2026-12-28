//! Translate the legacy project data without interpreting WASI versions as
//! Clojure dependencies or rewriting either input manifest.
use super::*;
use std::io::Write;

fn insert(out: &mut Manifest, key: Value, value: Value) -> Result<(), String> {
    if let Some(old) = out.get(&key) {
        if *old != value {
            return Err(format!(
                "migration conflict at {}",
                edn::print(&key).map_err(|e| e.to_string())?
            ));
        }
    }
    out.insert(key, value);
    Ok(())
}

pub fn translate(source: &str, existing: Option<&str>) -> Result<String, String> {
    let mut result = existing.map(parse).transpose()?.unwrap_or_default();
    for (key, value) in parse(source)? {
        let renamed = match edn::print(&key).map_err(|e| e.to_string())?.as_str() {
            ":src-paths" => Value::keyword("paths"),
            ":worlds" => Value::keyword("suss/worlds"),
            ":build-dir" => Value::keyword("suss/build-dir"),
            ":optimize" => Value::keyword("suss/optimize"),
            ":deps" => {
                if !matches!(value,Value::Map(ref entries) if entries.is_empty()) {
                    return Err("legacy :deps are WASI dependency versions and cannot be converted to Clojure coordinates".into());
                }
                continue;
            }
            _ => key,
        };
        insert(&mut result, renamed, value)?;
    }
    let text = edn::print_pretty(&Value::Map(result.clone())).map_err(|e| e.to_string())?;
    if parse(&text)? != result {
        return Err("migrated EDN failed round-trip validation".into());
    }
    Ok(format!("{text}\n"))
}

pub fn migrate(path: &Path, source: &str, dry_run: bool) -> Result<String, String> {
    let target = path.with_file_name("deps.edn");
    let existing = match fs::read_to_string(&target) {
        Ok(data) => Some(data),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", target.display())),
    };
    let output =
        translate(source, existing.as_deref()).map_err(|e| format!("{}: {e}", path.display()))?;
    if dry_run {
        return Ok(output);
    }
    if let Some(data) = existing {
        if parse(&data)? == parse(&output)? {
            return Ok(format!(
                "{} already contains these settings\n",
                target.display()
            ));
        }
        return Err(format!(
            "{} already exists, use --dry-run to preview merged data",
            target.display()
        ));
    }
    let error = |e: std::io::Error| format!("{}: {e}", target.display());
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("missing project directory")?)
            .map_err(error)?;
    file.write_all(output.as_bytes()).map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist_noclobber(&target)
        .map_err(|e| error(e.error))?;
    Ok(format!("Created {}\n", target.display()))
}

#[test]
fn preserve_existing_data_and_reject_ambiguous_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let legacy = tmp.path().join("deps.sus");
    let dest = tmp.path().join("deps.edn");
    let data = r#"{:src-paths ["app"] :worlds {} :deps {} :other/data demo/name}"#;
    fs::write(&legacy, data).unwrap();
    let preview = migrate(&legacy, data, true).unwrap();
    assert!(!dest.exists());
    assert!(preview.contains(":suss/worlds") && preview.contains(":other/data"));
    let extra = "{:aliases {:dev {:extra-paths [\"dev\"]}}}";
    fs::write(&dest, extra).unwrap();
    let merged = migrate(&legacy, data, true).unwrap();
    assert!(merged.contains(":aliases") && merged.contains(":paths"));
    assert!(migrate(&legacy, data, false).is_err());
    assert_eq!(fs::read_to_string(&dest).unwrap(), extra);
    assert!(
        translate(r#"{:deps {:wasi/http "0.3.1"}}"#, None)
            .unwrap_err()
            .contains("WASI")
    );
    assert!(
        translate(data, Some("{:paths []}"))
            .unwrap_err()
            .contains("conflict")
    );
    fs::remove_file(&dest).unwrap();
    migrate(&legacy, data, false).unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), preview);
    assert_eq!(fs::read_to_string(&legacy).unwrap(), data);
}
