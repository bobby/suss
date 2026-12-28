//! Discover tag declarations without loading code or extending EDN parsing.
use super::*;
use suss_reader::forms::{Kind, read_forms, resolve_conditionals};

#[derive(Debug, Serialize)]
pub struct Registration {
    pub handler: String,
    pub namespace: String,
    pub manifest: PathBuf,
}

impl Basis {
    pub fn data_readers(&self) -> Result<BTreeMap<String, Registration>, String> {
        let mut readers: BTreeMap<String, Registration> = BTreeMap::new();
        for root in &self.roots {
            let path = root.path.join("data_readers.cljc");
            let text = match fs::read_to_string(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("{}: {e}", path.display())),
                Ok(text) => text,
            };
            if root.revision.is_some() && !physical(&path)?.starts_with(&root.local_root) {
                return Err(format!(
                    "{}: tag declarations escape Git checkout",
                    path.display()
                ));
            }
            let forms = read_forms(&text)
                .and_then(resolve_conditionals)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let Some(Kind::Map(entries)) =
                forms.first().map(|f| &f.kind).filter(|_| forms.len() == 1)
            else {
                return Err(format!("{}: expected a data reader map", path.display()));
            };
            for pair in entries.chunks_exact(2) {
                let at = format!("{} at byte {}", path.display(), pair[0].span.start);
                let (Kind::Symbol(tag), Kind::Symbol(handler)) = (&pair[0].kind, &pair[1].kind)
                else {
                    return Err(format!(
                        "{at}: expected tag symbol and qualified portable handler"
                    ));
                };
                let tag = tag.to_string();
                if matches!(tag.as_str(), "uuid" | "inst") {
                    return Err(format!("{at}: reserved tag {tag}"));
                }
                let namespace = handler.namespace.clone().ok_or_else(|| {
                    format!("{at}: unsupported unqualified handler {handler} for {tag}")
                })?;
                if let Some(previous) = readers.get(&tag) {
                    return Err(format!(
                        "{at}: duplicate reader for {tag} from {}",
                        previous.manifest.display()
                    ));
                }
                readers.insert(
                    tag,
                    Registration {
                        handler: handler.to_string(),
                        namespace,
                        manifest: path.clone(),
                    },
                );
            }
        }
        Ok(readers)
    }
}

#[test]
fn portable_registrations_are_data_only_and_unambiguous() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("deps.edn");
    for name in ["src", "test"] {
        fs::create_dir(root.join(name)).unwrap()
    }
    fs::write(&manifest, r#"{:paths ["src" "test"]}"#).unwrap();
    let basis = Basis::load(&manifest).unwrap();
    fs::write(
        root.join("src/data_readers.cljc"),
        "{demo/id #?(:clj host/read :suss demo.ids/read-id)}",
    )
    .unwrap();
    assert_eq!(
        basis.data_readers().unwrap()["demo/id"].handler,
        "demo.ids/read-id"
    );
    assert!(parse("{:data #demo/id 1}").is_err());
    for (bad, msg) in [
        ("{demo/id demo.ids/other}", "duplicate"),
        ("{demo/u read}", "unqualified"),
        ("{demo/u (shell 1)}", "qualified"),
        ("{uuid test/uuid}", "reserved"),
    ] {
        fs::write(root.join("test/data_readers.cljc"), bad).unwrap();
        assert!(basis.data_readers().unwrap_err().contains(msg));
    }
}
