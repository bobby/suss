//! The preparation marker is project data. Acquisition never executes a task.
use super::*;

pub struct Preparation {
    pub alias: String,
    pub function: String,
    pub marker: PathBuf,
}

impl Preparation {
    pub fn read(data: &Manifest) -> Result<Option<Self>, String> {
        let Some(spec) = data.get(&Value::keyword("deps/prep-lib")) else {
            return Ok(None);
        };
        let Value::Map(spec) = spec else {
            return Err(":deps/prep-lib must be a map".into());
        };
        let (
            Some(Value::Keyword(alias)),
            Some(Value::Symbol(function)),
            Some(Value::String(marker)),
        ) = (
            spec.get(&Value::keyword("alias")),
            spec.get(&Value::keyword("fn")),
            spec.get(&Value::keyword("ensure")),
        )
        else {
            return Err(":deps/prep-lib requires :alias, :fn and :ensure".into());
        };
        let marker = PathBuf::from(marker);
        if marker.as_os_str().is_empty()
            || !marker
                .components()
                .all(|v| matches!(v, std::path::Component::Normal(_)))
        {
            return Err(":deps/prep-lib :ensure must be a project-relative path".into());
        }
        Ok(Some(Self {
            alias: alias.to_string(),
            function: function.to_string(),
            marker,
        }))
    }
    pub fn verify(&self, root: &Path) -> Result<(), String> {
        let marker = root.join(&self.marker);
        let target = physical(&marker).map_err(|e| {
            format!(
                "unmet :deps/prep-lib, run suss --allow-build deps prep in a local library project, or publish the output with a Git dependency: {e}"
            )
        })?;
        if !target.starts_with(physical(root)?) || !(target.is_dir() || target.is_file()) {
            return Err(format!(
                "invalid :deps/prep-lib output {}",
                marker.display()
            ));
        }
        Ok(())
    }
}
#[test]
fn prep_marker_is_required_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let data =
        parse(r#"{:deps/prep-lib {:alias :build :fn prep :ensure "target/generated"}}"#).unwrap();
    let prep = Preparation::read(&data).unwrap().unwrap();
    assert_eq!(prep.alias, ":build");
    assert!(prep.verify(dir.path()).unwrap_err().contains("unmet"));
    fs::create_dir_all(dir.path().join("target/generated")).unwrap();
    prep.verify(dir.path()).unwrap();
    let bad = parse(r#"{:deps/prep-lib {:alias :build :fn prep :ensure "../outside"}}"#).unwrap();
    assert!(Preparation::read(&bad).is_err());
}
