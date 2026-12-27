//! tools.deps 0.31.1629 and tools.deps.edn 0.9.27 are the development
//! oracles. An alias definition is overlaid across files before the selected
//! aliases are combined. Replacement keys act on the project layer only.
use super::{Manifest, Value, parse};
use std::collections::BTreeSet;

fn kw(s: &str) -> Value {
    Value::keyword(s)
}

#[derive(Debug, Default)]
pub struct Layers {
    pub user: Vec<Manifest>,
    pub project: Manifest,
    pub extra: Manifest,
}

#[derive(Debug, Default)]
pub struct Effective {
    pub data: Manifest,
    pub args: Manifest,
    pub warnings: Vec<String>,
}

fn map<'a>(value: &'a Value, name: &str) -> Result<&'a Manifest, String> {
    match value.unmeta() {
        Value::Map(entries) => Ok(entries),
        _ => Err(format!("{name} must be a map")),
    }
}

fn vector<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], String> {
    match value.unmeta() {
        Value::Vector(v) => Ok(v),
        _ => Err(format!("{name} must be a vector")),
    }
}

fn overlay(target: &mut Manifest, layer: &Manifest) {
    for (key, value) in layer {
        if let (Some(Value::Map(old)), Value::Map(new)) = (target.get_mut(key), value) {
            old.extend(new.clone());
        } else if !matches!(value, Value::Nil) || !target.contains_key(key) {
            target.insert(key.clone(), value.clone());
        }
    }
}

fn merge_arg(args: &mut Manifest, key: &Value, value: &Value) -> Result<(), String> {
    let name = super::edn::print(key).map_err(|e| e.to_string())?;
    match name.as_str() {
        ":paths" | ":replace-paths" | ":extra-paths" | ":jvm-opts" => {
            let items = vector(value, &name)?;
            let Value::Vector(out) = args
                .entry(key.clone())
                .or_insert_with(|| Value::Vector(vec![]))
            else {
                return Err(format!("invalid {name}"));
            };
            for item in items {
                if name == ":jvm-opts" || !out.contains(item) {
                    out.push(item.clone())
                }
            }
        }
        ":main-opts" | ":exec-fn" | ":ns-default" => {
            if !matches!(value, Value::Nil) {
                args.insert(key.clone(), value.clone());
            }
        }
        _ => {
            if matches!(
                name.as_str(),
                ":deps"
                    | ":extra-deps"
                    | ":replace-deps"
                    | ":override-deps"
                    | ":default-deps"
                    | ":ns-aliases"
                    | ":classpath-overrides"
            ) {
                map(value, &name)?;
            }
            overlay(args, &Manifest::from([(key.clone(), value.clone())]));
        }
    }
    Ok(())
}

impl Layers {
    pub fn resolve(mut self, selected: &[Value]) -> Result<Effective, String> {
        let mut effective = Effective::default();
        for alias in selected {
            let mut definition = Manifest::new();
            let mut found = false;
            let name = super::edn::print(alias).map_err(|e| e.to_string())?;
            for layer in self.user.iter().chain([&self.project, &self.extra]) {
                if let Some(aliases) = layer.get(&kw("aliases")) {
                    if let Some(entry) = map(aliases, ":aliases")?.get(alias) {
                        definition.extend(map(entry, &name)?.clone());
                        found = true;
                    }
                }
            }
            if !found {
                effective.warnings.push(format!("undeclared alias {name}"));
            }
            for (key, value) in definition {
                merge_arg(&mut effective.args, &key, &value)
                    .map_err(|e| format!(":aliases {name} {e}"))?;
            }
        }
        let args = &effective.args;
        if args.contains_key(&kw("jvm-opts")) {
            effective
                .warnings
                .push(":jvm-opts applies only to a JVM, ignored by Suss".into());
        }
        for key in ["classpath-overrides", "skip-cp"] {
            if args.contains_key(&kw(key)) {
                return Err(format!("unsupported selected alias option :{key}"));
            }
        }
        if args.contains_key(&kw("paths")) || args.contains_key(&kw("replace-paths")) {
            let mut paths = vec![];
            for key in ["paths", "replace-paths"] {
                if let Some(v) = args.get(&kw(key)) {
                    paths.extend_from_slice(vector(v, key)?)
                }
            }
            self.project.insert(kw("paths"), Value::Vector(paths));
        }
        if args.contains_key(&kw("deps")) || args.contains_key(&kw("replace-deps")) {
            let mut deps = Manifest::new();
            for key in ["deps", "replace-deps"] {
                if let Some(v) = args.get(&kw(key)) {
                    deps.extend(map(v, key)?.clone())
                }
            }
            self.project.insert(kw("deps"), Value::Map(deps));
        }
        let data = &mut effective.data;
        *data = parse(r#"{:paths ["src"]}"#)?;
        for layer in self.user.iter().chain([&self.project, &self.extra]) {
            overlay(data, layer);
        }
        if let Some(extra) = args.get(&kw("extra-deps")) {
            let mut deps = data
                .get(&kw("deps"))
                .map(|v| map(v, ":deps"))
                .transpose()?
                .cloned()
                .unwrap_or_default();
            deps.extend(map(extra, ":extra-deps")?.clone());
            data.insert(kw("deps"), Value::Map(deps));
        }
        let mut paths = Vec::new();
        if let Some(v) = args.get(&kw("extra-paths")) {
            paths.extend_from_slice(vector(v, ":extra-paths")?)
        }
        paths.extend_from_slice(vector(&data[&kw("paths")], ":paths")?);
        let mut expanded = vec![];
        expand(
            &paths,
            data,
            &mut vec![],
            &mut BTreeSet::new(),
            &mut expanded,
        )?;
        data.insert(kw("paths"), Value::Vector(expanded));
        Ok(effective)
    }
}

fn expand(
    paths: &[Value],
    data: &Manifest,
    stack: &mut Vec<Value>,
    visited: &mut BTreeSet<Value>,
    out: &mut Vec<Value>,
) -> Result<(), String> {
    for path in paths {
        match path {
            Value::String(_) => out.push(path.clone()),
            Value::Keyword(_) => {
                if stack.len() >= 64 || stack.contains(path) {
                    return Err("cyclic or excessively nested :paths alias".into());
                }
                if !visited.insert(path.clone()) {
                    continue;
                }
                let aliases = data.get(&kw("aliases")).ok_or("missing :paths alias")?;
                let value = map(aliases, ":aliases")?
                    .get(path)
                    .ok_or("missing :paths alias")?;
                stack.push(path.clone());
                expand(vector(value, ":paths alias")?, data, stack, visited, out)?;
                stack.pop();
            }
            _ => return Err(":paths must contain strings or path aliases".into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_aliases_expand_once_and_reject_cycles() {
        let resolve = |source: &str| {
            Layers {
                project: parse(source).unwrap(),
                ..Default::default()
            }
            .resolve(&[])
        };
        let result =
            resolve(r#"{:paths [:dev :lib] :aliases {:dev [:lib :lib] :lib ["src"]}}"#).unwrap();
        assert_eq!(
            result.data[&kw("paths")],
            Value::Vector(vec![Value::String("src".into())])
        );
        assert!(resolve("{:paths [:a] :aliases {:a [:b] :b [:a]}}").is_err());
    }
    #[test]
    fn oracle_path_order_and_execution_options() {
        // clojure-tools 1.12.6.1673, tools.deps/create-basis with :root {:paths ["src"]}.
        for (aliases, expected, main) in [
            (vec!["a", "b"], vec!["dev", "test", "legacy", "new"], "b"),
            (vec!["b", "a"], vec!["test", "dev", "legacy", "new"], "a"),
            (vec!["missing"], vec!["source"], ""),
        ] {
            let layers=Layers{
                user:vec![parse(r#"{:aliases {:a {:extra-paths ["dev"] :main-opts ["user"]}}}"#).unwrap()],
                project:parse(r#"{:paths ["source"] :aliases {:a {:main-opts ["a"] :exec-args {:a 1}} :b {:extra-paths ["test" "dev"] :paths ["legacy"] :replace-paths ["new"] :exec-args {:b 2} :main-opts ["b"]}}}"#).unwrap(),
                extra:parse("{:aliases {:b {:ns-default run}}}").unwrap()
            };
            let resolved = layers
                .resolve(&aliases.into_iter().map(kw).collect::<Vec<_>>())
                .unwrap();
            assert_eq!(
                resolved.data[&kw("paths")],
                Value::Vector(
                    expected
                        .into_iter()
                        .map(|s| Value::String(s.into()))
                        .collect()
                )
            );
            if main.is_empty() {
                assert!(resolved.args.is_empty());
                assert_eq!(resolved.warnings.len(), 1)
            } else {
                assert_eq!(
                    resolved.args[&kw("main-opts")],
                    Value::Vector(vec![Value::String(main.into())])
                );
                assert_eq!(
                    resolved.args[&kw("exec-args")],
                    Value::Map(parse("{:a 1 :b 2}").unwrap())
                );
                assert!(matches!(resolved.args[&kw("ns-default")], Value::Symbol(_)));
            }
        }
    }
    #[test]
    fn replacement_only_targets_project_and_extra_deps_win() {
        let result=Layers{
            user:vec![parse("{:deps {user/lib {}}}").unwrap()],
            project:parse("{:deps {drop/lib {}} :aliases {:a {:deps {old/lib {}} :replace-deps {demo/lib {:v 1}} :override-deps {override/lib {}}} :b {:extra-deps {demo/lib {:v 2}} :default-deps {default/lib {}}}}}").unwrap(),
            extra:parse("{:deps {extra/lib {}}}").unwrap(),
        }.resolve(&[kw("a"),kw("b")]).unwrap();
        assert_eq!(
            result.data[&kw("deps")],
            Value::Map(parse("{user/lib {} extra/lib {} old/lib {} demo/lib {:v 2}}").unwrap())
        );
        for name in ["default-deps", "override-deps"] {
            assert!(result.args.contains_key(&kw(name)))
        }
    }
}
