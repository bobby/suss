//! Data-only launch descriptors for -X and -T. The compiled session loads
//! the namespace and calls the function with one quoted argument map.
use super::{Manifest, Value, edn};
use Value::{List, Map, Vector};
use suss_reader::Symbol;

fn read(text: &str) -> Result<Value, String> {
    edn::read_one(text, &edn::Options::default())
        .map_err(|e| format!("invalid execution argument {text:?}: {e}"))
}

fn assign(mut target: &mut Value, key: Value, value: Value) -> Result<(), String> {
    let path = match key {
        Vector(path) | List(path) => path,
        other => vec![other],
    };
    let (last, parents) = path.split_last().ok_or("empty execution argument path")?;
    for k in parents {
        if *target == Value::Nil {
            *target = Map(Manifest::new());
        }
        let Map(m) = target else {
            return Err("execution argument path crosses a non-map".into());
        };
        target = m.entry(k.clone()).or_insert(Value::Nil);
    }
    if *target == Value::Nil {
        *target = Map(Manifest::new());
    }
    let Map(m) = target else {
        return Err("execution argument target must be a map".into());
    };
    m.insert(last.clone(), value);
    Ok(())
}

pub fn invocation(options: &Manifest, args: &[String]) -> Result<String, String> {
    let opt = |key| options.get(&Value::keyword(key));
    let mut values = args
        .iter()
        .map(|s| read(s))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .peekable();
    let function = match values.peek() {
        Some(Value::Symbol(_)) => values.next(),
        _ => opt("exec-fn").cloned(),
    };
    let Some(Value::Symbol(mut name)) = function else {
        return Err("expected a function symbol on the command line or in :exec-fn".into());
    };
    let namespace = if let Some(ns) = &name.namespace {
        let key = Value::Symbol(Symbol::parse(ns));
        match opt("ns-aliases") {
            Some(Map(aliases)) => aliases.get(&key).cloned().unwrap_or(key),
            _ => key,
        }
    } else {
        opt("ns-default")
            .cloned()
            .ok_or("unqualified execution function requires :ns-default")?
    };
    let Value::Symbol(ns) = &namespace else {
        return Err("expected a namespace symbol".into());
    };
    if ns.namespace.is_some() {
        return Err("expected a simple namespace symbol".into());
    }
    name.namespace = Some(ns.name.clone());
    let mut data = opt("exec-args")
        .cloned()
        .unwrap_or_else(|| Map(Manifest::new()));
    if !matches!(data, Map(_)) {
        return Err(":exec-args must be a map".into());
    }
    while let Some(key) = values.next() {
        if let Some(value) = values.next() {
            assign(&mut data, key, value)?;
        } else if let (Map(target), Map(trailing)) = (&mut data, key) {
            target.extend(trailing);
        } else {
            return Err("expected EDN key/value pairs or a trailing map".into());
        }
    }
    let symbol = |s| Value::Symbol(Symbol::parse(s));
    let forms = [
        List(vec![
            symbol("ns"),
            symbol("user"),
            List(vec![Value::keyword("require"), Vector(vec![namespace])]),
        ]),
        List(vec![Value::Symbol(name), List(vec![symbol("quote"), data])]),
    ];
    forms
        .iter()
        .map(|v| edn::print(v).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()
        .map(|v| v.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn execution_arguments() {
        let opts = crate::parse("{:exec-fn run :ns-default demo.task :ns-aliases {t demo.task} :exec-args {:x 1 :n {:a 2}}}").unwrap();
        let launch = |args: &[&str]| {
            invocation(
                &opts,
                &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            )
        };
        let expected =
            "(ns user (:require [demo.task]))\n(demo.task/run (quote {:n {:a 2, :b 7}, :x 9}))";
        assert_eq!(
            launch(&["t/run", ":x", "9", "[:n :b]", "7"]).unwrap(),
            expected
        );
        assert_eq!(launch(&["[:n :b]", "7", "{:x 9}"]).unwrap(), expected);
        assert!(
            launch(&["demo.task/run", ":x", "(f)"])
                .unwrap()
                .contains("(quote")
        );
        for invalid in [
            &[":x"][..],
            &["[:x :a]", "3"],
            &["demo/run)"],
            &["#=(exit)"],
            &["[]", "2"],
        ] {
            assert!(launch(invalid).is_err(), "{invalid:?}");
        }
    }
}
