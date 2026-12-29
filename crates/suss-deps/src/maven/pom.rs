//! Static POM model only. Plugin and lifecycle configuration never runs.
//! As in Maven, a child inherits uninterpolated declarations and replaces
//! them by coordinate. Properties then expand once, with the child's values.
use super::*;
use roxmltree::Node;
use suss_reader::Symbol;

fn child<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Node<'a, 'a>> {
    node.children()
        .find(|v| v.is_element() && v.tag_name().name() == tag)
}
/// Element text. Comments can split it into several nodes.
fn content(node: Node<'_, '_>) -> String {
    let parts = node.children().filter(Node::is_text);
    let text: String = parts.filter_map(|v| v.text()).collect();
    text.trim().into()
}
fn text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|v| v.is_element() && v.tag_name().name() == tag)
        .map(content)
        .filter(|text| !text.is_empty())
}
fn required(node: Node<'_, '_>, tag: &str) -> Result<String, String> {
    text(node, tag).ok_or_else(|| format!("POM missing {tag}"))
}
fn elements<'a>(node: Node<'a, 'a>, tag: &str) -> impl Iterator<Item = Node<'a, 'a>> {
    child(node, tag)
        .into_iter()
        .flat_map(|v| v.children().filter(Node::is_element))
}

/// group:artifact:type:classifier, as Maven matches managed declarations.
type Key = [String; 4];

#[derive(Clone)]
struct Declaration {
    key: Key,
    version: Option<String>,
    scope: Option<String>,
    optional: Option<String>,
    exclusions: Vec<[String; 2]>,
}
impl Declaration {
    fn read(node: Node<'_, '_>) -> Result<Self, String> {
        Ok(Self {
            key: [
                required(node, "groupId")?,
                required(node, "artifactId")?,
                text(node, "type").unwrap_or("jar".into()),
                text(node, "classifier").unwrap_or_default(),
            ],
            version: text(node, "version"),
            scope: text(node, "scope"),
            optional: text(node, "optional"),
            exclusions: elements(node, "exclusions")
                .map(|ex| Ok([required(ex, "groupId")?, required(ex, "artifactId")?]))
                .collect::<Result<_, String>>()?,
        })
    }
}
fn declare(into: &mut Vec<Declaration>, node: Node<'_, '_>) -> Result<(), String> {
    for dep in elements(node, "dependencies") {
        let dep = Declaration::read(dep)?;
        match into.iter_mut().find(|prior| prior.key == dep.key) {
            Some(prior) => *prior = dep,
            None => into.push(dep),
        }
    }
    Ok(())
}

struct Resource {
    directory: String,
    filtered: bool,
}

#[derive(Default)]
pub(super) struct Model {
    managed: Vec<Declaration>,
    dependencies: Vec<Declaration>,
    properties: BTreeMap<String, String>,
    source: Option<String>,
    resources: Vec<Resource>,
    pub identity: String,
    /// Skip and record what Suss does not support, instead of failing.
    lenient: bool,
    skipped: Vec<String>,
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
    pub fn read(ctx: &Context<'_>, input: &str, lenient: bool, depth: usize) -> Result<Self, String> {
        if depth > 12 {
            return Err("POM parent chain too deep".into());
        }
        let doc = roxmltree::Document::parse(input).map_err(|e| e.to_string())?;
        let root = doc.root_element();
        if root.tag_name().name() != "project" {
            return Err("expected Maven project".into());
        }
        let profiles = elements(root, "profiles").any(|p| {
            child(p, "activation").is_some()
                || child(p, "dependencies").is_some()
                || child(p, "dependencyManagement").is_some()
        });
        if profiles && !lenient {
            return Err("unsupported Maven dependency profiles".into());
        }
        let parent = child(root, "parent");
        let mut model = if let Some(p) = parent {
            let id = format!("{}/{}", required(p, "groupId")?, required(p, "artifactId")?);
            let version = required(p, "version")?;
            let xml = ctx.download(&id, &version, "pom")?;
            let parent = Self::read(ctx, std::str::from_utf8(&xml).map_err(err)?, lenient, depth + 1)?;
            if parent.identity != format!("{id}@{version}") {
                return Err("Maven parent identity mismatch".into());
            }
            parent
        } else {
            Self::default()
        };
        model.lenient = lenient;
        if profiles {
            model.skipped.push(format!("unsupported Maven dependency profiles of {}", required(root, "artifactId")?));
        }
        for field in elements(root, "properties") {
            let name = field.tag_name().name().to_owned();
            model.properties.insert(name, content(field));
        }
        for field in ["groupId", "artifactId", "version"] {
            let inherited = parent.and_then(|p| text(p, field));
            let value = text(root, field)
                .or_else(|| inherited.clone().filter(|_| field != "artifactId"))
                .ok_or_else(|| format!("POM missing {field}"))?;
            for prefix in ["project", "pom"] {
                let key = format!("{prefix}.{field}");
                model.properties.insert(key, value.clone());
                let key = format!("{prefix}.parent.{field}");
                match &inherited {
                    Some(value) => model.properties.insert(key, value.clone()),
                    None => model.properties.remove(&key),
                };
            }
        }
        model.identity =
            model.expand("${project.groupId}/${project.artifactId}@${project.version}")?;
        if let Some(section) = child(root, "dependencyManagement") {
            declare(&mut model.managed, section)?;
        }
        declare(&mut model.dependencies, root)?;
        if let Some(build) = child(root, "build") {
            if let Some(path) = text(build, "sourceDirectory") {
                model.source = Some(path);
            }
            let resources = elements(build, "resources")
                .map(|resource| {
                    Ok(Resource {
                        directory: required(resource, "directory")?,
                        filtered: child(resource, "includes").is_some()
                            || child(resource, "excludes").is_some()
                            || text(resource, "filtering").as_deref() == Some("true"),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            if !resources.is_empty() {
                model.resources = resources;
            }
        }
        Ok(model)
    }

    fn key(&self, key: &Key) -> Result<Key, String> {
        let [group, artifact, kind, classifier] = key;
        Ok([
            self.expand(group)?,
            self.expand(artifact)?,
            self.expand(kind)?,
            self.expand(classifier)?,
        ])
    }

    /// Compile and runtime dependencies with managed values applied.
    fn deps(&self) -> Result<(Manifest, Vec<String>), String> {
        let mut skipped = self.skipped.clone();
        let mut managed = BTreeMap::new();
        for dep in &self.managed {
            let key = match self.key(&dep.key) {
                Err(_) if self.lenient => continue,
                key => key?,
            };
            if dep.scope.as_deref() == Some("import") {
                let error = format!("unsupported imported BOM {}/{}", key[0], key[1]);
                if self.lenient {
                    skipped.push(error);
                    continue;
                }
                return Err(error);
            }
            managed.insert(key, dep);
        }
        let mut deps = Manifest::new();
        for dep in &self.dependencies {
            match self.dependency(dep, &managed) {
                Ok(Some((name, coord))) => {
                    deps.insert(name, coord);
                }
                Ok(None) => (),
                Err(error) if self.lenient => skipped.push(format!("{}/{}: {error}", dep.key[0], dep.key[1])),
                Err(error) => return Err(error),
            }
        }
        Ok((deps, skipped))
    }

    fn dependency(&self, dep: &Declaration, managed: &BTreeMap<Key, &Declaration>) -> Result<Option<(Value, Value)>, String> {
            let key = self.key(&dep.key)?;
            let defaults = managed.get(&key).copied();
            let choose = |own: &Option<String>, inherited: Option<&Option<String>>| {
                let value = own.as_ref().or_else(|| inherited?.as_ref());
                value.map(|v| self.expand(v)).transpose()
            };
            let scope = choose(&dep.scope, defaults.map(|d| &d.scope))?;
            match scope.as_deref().unwrap_or("compile") {
                "test" | "provided" => return Ok(None),
                "compile" | "runtime" => (),
                scope => return Err(format!("unsupported Maven scope {scope}")),
            }
            match choose(&dep.optional, None)?.as_deref().unwrap_or("false") {
                "true" => return Ok(None),
                "false" => (),
                _ => return Err("unsupported Maven optional value".into()),
            }
            let [group, artifact, kind, classifier] = &key;
            let id = format!("{group}/{artifact}");
            if kind != "jar" || !classifier.is_empty() {
                return Err(format!("unsupported Maven classifier or type for {id}"));
            }
            let version = choose(&dep.version, defaults.map(|d| &d.version))?
                .ok_or_else(|| format!("missing managed version for {id}"))?;
            if self.lenient {
                super::pinned(group, artifact, &version)?;
            }
            let mut coord = Manifest::from([(kw("mvn/version"), Value::String(version))]);
            let exclusions = match defaults {
                Some(defaults) if dep.exclusions.is_empty() => &defaults.exclusions,
                _ => &dep.exclusions,
            };
            let mut excluded = vec![];
            for [group, artifact] in exclusions {
                let name = self.expand(&format!("{group}/{artifact}"))?;
                if name.contains('*') {
                    return Err("unsupported wildcard exclusions".into());
                }
                excluded.push(Value::Symbol(Symbol::parse(&name)));
            }
            if !excluded.is_empty() {
                coord.insert(kw("exclusions"), Value::Vector(excluded));
            }
            Ok(Some((Value::Symbol(Symbol::parse(&id)), Value::Map(coord))))
    }

    /// Source and resource roots, as tools.deps selects them. Conventional
    /// directories that the POM does not name are optional.
    fn paths(&self, root: &Path) -> Result<Vec<String>, String> {
        let mut paths = Vec::new();
        let mut add = |path: String, declared: bool| {
            if !paths.contains(&path) && (declared || root.join(&path).is_dir()) {
                paths.push(path);
            }
        };
        match &self.source {
            Some(path) => add(self.expand(path)?, true),
            None => add("src/main/java".into(), false),
        }
        add("src/main/clojure".into(), false);
        for resource in &self.resources {
            if resource.filtered {
                return Err("unsupported filtered POM resources".into());
            }
            add(self.expand(&resource.directory)?, true);
        }
        if self.resources.is_empty() {
            add("src/main/resources".into(), false);
        }
        Ok(paths)
    }

    /// The equivalent deps.edn. A local project has its directory as `root`.
    /// A JAR keeps every source at one root and ignores the build section.
    pub fn manifest(&self, root: Option<&Path>) -> Result<String, String> {
        let paths = match root {
            Some(root) => self.paths(root)?,
            None => vec!["src".into()],
        };
        let escapes = |path: &String| {
            use std::path::Component::{CurDir, Normal};
            Path::new(path)
                .components()
                .any(|c| !matches!(c, Normal(_) | CurDir))
        };
        if paths.iter().any(escapes) {
            return Err("POM path escapes project".into());
        }
        let (deps, skipped) = self.deps()?;
        let mut data = Manifest::from([
            (kw("deps"), Value::Map(deps)),
            (
                kw("paths"),
                Value::Vector(paths.into_iter().map(Value::String).collect()),
            ),
        ]);
        if !skipped.is_empty() {
            let skipped = skipped.into_iter().map(Value::String).collect();
            data.insert(kw("suss/skipped"), Value::Vector(skipped));
        }
        edn::print(&Value::Map(data)).map_err(err)
    }
}
