use super::NativeReplHost;
use std::io::Write;
impl<Out: Write, Err: Write> NativeReplHost<Out, Err> {
    pub(super) fn project_command(
        &mut self,
        command: &str,
        argument: &str,
    ) -> Result<String, String> {
        let (basis, locked) = self.project.as_mut().ok_or("missing project basis")?;
        if command == ":add-libs" {
            if *locked {
                return Err("locked session. Update deps.edn and the lock, then restart".into());
            }
            let candidate = basis.add_libraries(suss_deps::parse(argument)?)?;
            let paths = candidate.paths();
            self.session
                .append_source_paths(&paths[basis.roots.len()..]);
            *basis = candidate;
            return Ok(String::new());
        }
        crate::repl_sources::lookup(basis, command, argument)
    }
    /// Answer `(doc x)`, `(source x)` and `(apropos "x")` from the sources,
    /// unless the session defines the name itself.
    pub(super) fn repl_form(
        &self,
        forms: &[suss_reader::forms::Form],
    ) -> Result<Option<String>, String> {
        use crate::repl_sources::{Argument, form, lookup};
        let Some((command, head, argument)) = form(forms) else {
            return Ok(None);
        };
        let Some((basis, _)) = &self.project else {
            return Ok(None);
        };
        if head.namespace.is_none() && self.session.qualify(head).is_some() {
            return Ok(None);
        }
        let argument = match argument {
            Argument::Text(text) => text,
            Argument::Name(name) => {
                let (namespace, name) = self
                    .session
                    .qualify(name)
                    .ok_or_else(|| format!("no source definition for {name}"))?;
                format!("{namespace}/{name}")
            }
        };
        lookup(basis, command, &argument).map(Some)
    }
}
