use lexopt::prelude::*;
use std::{collections::BTreeMap, path::PathBuf};
use suss_deps::{Basis, contracts::bindings::Bindings};

#[derive(Debug)]
enum Input {
    Complete(String),
    Package(String),
    File(PathBuf),
}

#[derive(Debug)]
pub struct Request {
    input: Input,
    world: Option<String>,
    namespace: String,
    renames: BTreeMap<String, String>,
    output: Option<PathBuf>,
    check: bool,
}

impl Request {
    pub fn run(&self, basis: &Basis) -> Result<(), String> {
        let path = match &self.input {
            Input::Complete(prefix) => {
                let world = self
                    .world
                    .as_deref()
                    .ok_or("wit complete requires --world NAME")?;
                print!("{}", basis.completions(world, prefix)?.render()?);
                return Ok(());
            }
            Input::Package(name) => basis.binding_path(name)?,
            Input::File(path) => path.clone(),
        };
        let view =
            Bindings::generate(&path, self.world.as_deref(), &self.namespace, &self.renames)?;
        if let Some(out) = &self.output {
            view.materialize(out, self.check)
        } else {
            print!("{}", view.render()?);
            Ok(())
        }
    }
}

pub fn parse(parser: &mut lexopt::Parser) -> Result<Request, lexopt::Error> {
    let bind = match parser.value()?.string()?.as_str() {
        "bind" => true,
        "inspect" => false,
        "complete" => {
            let mut world = None;
            let mut prefix = None;
            while let Some(arg) = parser.next()? {
                match arg {
                    Long("world") if world.is_none() => world = Some(parser.value()?.string()?),
                    Value(s) if prefix.is_none() => prefix = Some(s.string()?),
                    other => return Err(other.unexpected()),
                }
            }
            return Ok(Request {
                input: Input::Complete(prefix.unwrap_or_default()),
                world,
                namespace: String::new(),
                renames: BTreeMap::new(),
                output: None,
                check: false,
            });
        }
        _ => return Err("expected wit inspect, wit complete or wit bind".into()),
    };
    let mut input = None;
    let mut world = None;
    let mut namespace = "host".to_owned();
    let mut renames = BTreeMap::new();
    let mut output = None;
    let mut check = false;
    while let Some(arg) = parser.next()? {
        match arg {
            Long("package") if input.is_none() => {
                input = Some(Input::Package(parser.value()?.string()?))
            }
            Value(s) if input.is_none() => input = Some(Input::File(s.into())),
            Long("world") if world.is_none() => world = Some(parser.value()?.string()?),
            Long("namespace") => namespace = parser.value()?.string()?,
            Long("rename") => {
                let text = parser.value()?.string()?;
                let (path, var) = text
                    .split_once('=')
                    .ok_or("expected --rename WIT-PATH=NS/VAR")?;
                if renames.insert(path.to_owned(), var.to_owned()).is_some() {
                    return Err("duplicate WIT rename".into());
                }
            }
            Short('o') | Long("output") if bind && output.is_none() => {
                output = Some(parser.value()?.into())
            }
            Long("check") if bind => check = true,
            other => return Err(other.unexpected()),
        }
    }
    let input = input.ok_or("expected a WIT path, component .wasm file or --package NAME")?;
    if check && output.is_none() {
        return Err("--check requires -o PATH".into());
    }
    Ok(Request {
        input,
        world,
        namespace,
        renames,
        output,
        check,
    })
}
