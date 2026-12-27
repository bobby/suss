use lexopt::prelude::*;
use std::{fs, path::PathBuf};
use suss_deps::Basis;

#[derive(Debug)]
pub struct Request {
    application: PathBuf,
    build: String,
    output: Option<PathBuf>,
    requirements: Option<PathBuf>,
}

impl Request {
    pub fn run(&self, basis: &Basis) -> Result<(), String> {
        let app = fs::read(&self.application)
            .map_err(|e| format!("{}: {e}", self.application.display()))?;
        let requirements = self
            .requirements
            .as_ref()
            .map(|path| {
                let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
                serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
            })
            .transpose()?;
        let (plan, bytes) = basis.compose_checked(&self.build, app, requirements.as_ref())?;
        if let Some(output) = &self.output {
            if output.try_exists().map_err(|e| e.to_string())? {
                let path = fs::canonicalize(output).map_err(|e| e.to_string())?;
                if self
                    .requirements
                    .as_ref()
                    .is_some_and(|p| p.canonicalize().as_ref().ok() == Some(&path))
                    || path == fs::canonicalize(&self.application).map_err(|e| e.to_string())?
                    || basis
                        .contracts(false)?
                        .components
                        .values()
                        .any(|provider| provider.path == path)
                {
                    return Err(format!("{} aliases a composition input", output.display()));
                }
            }
            suss_compile::build_cache::write_output(output, &bytes)
                .map_err(|e| format!("{}: {e}", output.display()))?;
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
        );
        Ok(())
    }
}

pub fn parse(parser: &mut lexopt::Parser) -> Result<Request, lexopt::Error> {
    let mut application = None;
    let mut build = None;
    let mut output = None;
    let mut plan = false;
    let mut requirements = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Value(s) if application.is_none() => application = Some(s.into()),
            Long("build") if build.is_none() => build = Some(parser.value()?.string()?),
            Long("requirements") if requirements.is_none() => {
                requirements = Some(parser.value()?.into())
            }
            Long("plan") => plan = true,
            Short('o') | Long("output") if output.is_none() => {
                output = Some(parser.value()?.into())
            }
            other => return Err(other.unexpected()),
        }
    }
    if plan == output.is_some() {
        return Err("choose either --plan or -o OUTPUT.wasm".into());
    }
    Ok(Request {
        application: application.ok_or("compose requires an input component")?,
        build: build.ok_or("compose requires --build NAME")?,
        output,
        requirements,
    })
}
