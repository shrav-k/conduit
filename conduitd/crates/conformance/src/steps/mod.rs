//! One module per existing input-dispatch arm.
use super::*;
mod core;
pub(super) use core::validate;
mod install_archive;
mod load;
mod machines;
mod read;
mod resolve_project;
mod restore_state;
mod schema_case;
mod shape;
pub(super) use shape::check as check_shape;
mod translate;
mod validate_values;
pub(super) struct Step<'a> {
    pub base: &'a Path,
    pub case: &'a Case,
    pub input: &'a Value,
    pub kind: &'a str,
    pub state: &'a State,
    pub context: &'a Context,
    pub spec: &'a Specification,
    pub symbols: &'a BTreeMap<String, Value>,
}
impl Step<'_> {
    fn file_bytes(&self, alias: &str) -> Checked<(String, Vec<u8>)> {
        let name = self
            .case
            .files
            .get(alias)
            .ok_or("undeclared file at /input; use a declared file alias")?;
        Ok((
            alias.into(),
            std::fs::read(self.base.join(name))
                .map_err(|e| sanitize("/input/file", Fault::Io(e.kind())))?,
        ))
    }
}
// Keep one line per dispatch arm for later input kinds.
#[rustfmt::skip]
pub(super) fn run(step: &Step<'_>) -> Execution<(Value, State)> {
    shape::check(step.input)?;
    let result=match step.kind {
        "restore-state" => restore_state::run(step),
        "install-archive" => install_archive::run(step),
        "resolve-project" | "register-project" | "registration-orders" => return resolve_project::run(step),
        "read" => read::run(step),
        "load" | "submit-files" => load::run(step),
        "translate" => translate::run(step),
        "schema-case" | "schema-admission" | "schema-evaluation" => schema_case::run(step),
        "validate-values" => validate_values::run(step),
        "machine-observe" | "machine-report" => machines::run(step),
        _ => return core::run(step),
    };
    result.map_err(Failure::Harness)
}
