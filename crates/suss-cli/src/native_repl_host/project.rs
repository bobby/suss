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
    pub(super) fn repl_form(
        &self,
        forms: &[suss_reader::forms::Form],
    ) -> Result<Option<String>, String> {
        match &self.project {
            Some((basis, _)) => crate::repl_sources::answer(basis, &self.session, forms),
            None => Ok(None),
        }
    }
}
