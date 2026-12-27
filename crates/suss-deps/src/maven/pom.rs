//! Static POM model only. Plugin and lifecycle configuration never runs.
use super::*;
use roxmltree::Node;
use suss_reader::Symbol;

fn child<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Node<'a, 'a>> {
    node.children()
        .find(|v| v.is_element() && v.tag_name().name() == tag)
}
fn text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    child(node, tag)?.text().map(str::trim)
}
fn required<'a>(node: Node<'a, 'a>, tag: &str) -> Result<&'a str, String> {
    text(node, tag).ok_or_else(|| format!("POM missing {tag}"))
}
fn elements<'a>(node: Node<'a, 'a>, tag: &str) -> impl Iterator<Item = Node<'a, 'a>> {
    child(node, tag)
        .into_iter()
        .flat_map(|v| v.children().filter(Node::is_element))
}
#[derive(Default)]
pub(super) struct Model {
    managed: BTreeMap<String, String>,
    properties: BTreeMap<String, String>,
    pub deps: Manifest,
    pub paths: Vec<String>,
    pub identity: String,
}
impl Model {
    fn expand(&self, input: &str) -> Result<String, String> {
        let mut s = input.to_owned();
        for _ in 0..32 {
            let Some(i) = s.find("${") else { return Ok(s) };
            let end = i + s[i..].find('}').ok_or("invalid POM property")?;
            let key = &s[i + 2..end];
            let v = self
                .properties
                .get(key)
                .ok_or_else(|| format!("unsupported POM property {key}"))?;
            if s.len() + v.len() > 65536 {
                return Err("POM property too large".into());
            }
            s.replace_range(i..=end, v);
        }
        Err("recursive POM properties".into())
    }
    pub fn read(ctx: &Context<'_>, input: &str, depth: usize) -> Result<Self, String> {
        if depth > 12 {
            return Err("POM parent chain too deep".into());
        }
        let doc = roxmltree::Document::parse(input).map_err(|e| e.to_string())?;
        let root = doc.root_element();
        if root.tag_name().name() != "project" {
            return Err("expected Maven project".into());
        }
        if elements(root, "profiles").any(|p| {
            child(p, "activation").is_some()
                || child(p, "dependencies").is_some()
                || child(p, "dependencyManagement").is_some()
        }) {
            return Err("unsupported Maven dependency profiles".into());
        }
        let parent = child(root, "parent");
        let mut model = if let Some(p) = parent {
            let id = format!("{}/{}", required(p, "groupId")?, required(p, "artifactId")?);
            let version = required(p, "version")?;
            let xml = ctx.download(&id, version, "pom")?;
            let parent = Self::read(ctx, std::str::from_utf8(&xml).map_err(err)?, depth + 1)?;
            if parent.identity != format!("{id}@{version}") {
                return Err("Maven parent identity mismatch".into());
            }
            parent
        } else {
            Self::default()
        };
        for field in elements(root, "properties") {
            if let Some(value) = field.text() {
                model
                    .properties
                    .insert(field.tag_name().name().to_owned(), value.trim().into());
            }
        }
        for field in ["groupId", "artifactId", "version"] {
            let value = text(root, field)
                .or_else(|| parent.and_then(|p| text(p, field)))
                .ok_or_else(|| format!("POM missing {field}"))?;
            let value = model.expand(value)?;
            model
                .properties
                .insert(format!("project.{field}"), value.clone());
            model.properties.insert(format!("pom.{field}"), value);
        }
        model.identity =
            model.expand("${project.groupId}/${project.artifactId}@${project.version}")?;
        if let Some(section) = child(root, "dependencyManagement") {
            for dep in elements(section, "dependencies") {
                let id = model.id(dep)?;
                if child(dep, "exclusions").is_some()
                    || child(dep, "scope").is_some()
                    || child(dep, "optional").is_some()
                {
                    return Err(format!("unsupported managed options for {id}"));
                }
                model
                    .managed
                    .insert(id, model.expand(required(dep, "version")?)?);
            }
        }
        for dep in elements(root, "dependencies") {
            let scope = model.expand(text(dep, "scope").unwrap_or("compile"))?;
            match scope.as_str() {
                "test" | "provided" => continue,
                "compile" | "runtime" => (),
                _ => return Err(format!("unsupported Maven scope {scope}")),
            }
            match model
                .expand(text(dep, "optional").unwrap_or("false"))?
                .as_str()
            {
                "true" => continue,
                "false" => (),
                _ => return Err("unsupported Maven optional value".into()),
            }
            let id = model.id(dep)?;
            let version = match text(dep, "version") {
                Some(v) => model.expand(v)?,
                None => model
                    .managed
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| format!("missing managed version for {id}"))?,
            };
            let mut coord = Manifest::from([(kw("mvn/version"), Value::String(version))]);
            let mut exclusions = vec![];
            for ex in elements(dep, "exclusions") {
                let name = model.id(ex)?;
                if name.contains('*') {
                    return Err("wildcard exclusions unsupported".into());
                }
                exclusions.push(Value::Symbol(Symbol::parse(&name)));
            }
            if !exclusions.is_empty() {
                coord.insert(kw("exclusions"), Value::Vector(exclusions));
            }
            model
                .deps
                .insert(Value::Symbol(Symbol::parse(&id)), Value::Map(coord));
        }
        model.paths.clear();
        if let Some(build) = child(root, "build") {
            if let Some(path) = text(build, "sourceDirectory") {
                model.paths.push(model.expand(path)?)
            }
            for resource in elements(build, "resources") {
                if child(resource, "includes").is_some()
                    || child(resource, "excludes").is_some()
                    || text(resource, "filtering") == Some("true")
                {
                    return Err("unsupported filtered POM resources".into());
                }
                model
                    .paths
                    .push(model.expand(required(resource, "directory")?)?);
            }
        }
        if model.paths.is_empty() {
            model.paths = vec!["src/main/clojure".into(), "src/main/resources".into()]
        }
        Ok(model)
    }
    fn id(&self, n: Node<'_, '_>) -> Result<String, String> {
        if child(n, "classifier").is_some() || text(n, "type").unwrap_or("jar") != "jar" {
            return Err("unsupported Maven classifier or type".into());
        }
        self.expand(&format!(
            "{}/{}",
            required(n, "groupId")?,
            required(n, "artifactId")?
        ))
    }
    pub fn manifest(self, local: bool) -> Result<String, String> {
        let paths = if local {
            self.paths
        } else {
            vec!["src".into()]
        };
        let data = Manifest::from([
            (kw("deps"), Value::Map(self.deps)),
            (
                kw("paths"),
                Value::Vector(paths.into_iter().map(Value::String).collect()),
            ),
        ]);
        edn::print(&Value::Map(data)).map_err(err)
    }
}
