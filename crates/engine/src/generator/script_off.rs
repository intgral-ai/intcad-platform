//! The generator script when this build carries no script runtime (the `scripts` feature is off):
//! a package that has a script is refused when it is loaded, with the reason.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value as Json;

use super::ScriptError;
use crate::generator::code_template::{Params, Template};
use crate::generator::csv_table::Table;

/// What a generator's script is refused with in this build.
pub const NO_SCRIPTS: &str = "this build does not run generator scripts";

/// The largest script source a generator package may hold, in bytes: the script runtime's
/// generator limit, so a package is read the same way with and without the runtime.
pub(in crate::generator) fn source_limit() -> usize {
    32 * 1024
}

/// A script that never compiles: there is no runtime to run it.
pub struct Script(());

impl Script {
    pub fn compile(_source: &str, _templates: Arc<Vec<Template>>, _tables: Arc<BTreeMap<String, Table>>) -> Result<Script, ScriptError> {
        Err(ScriptError::Script(NO_SCRIPTS.into()))
    }

    pub fn defines(&self, _name: &str, _arity: usize) -> bool {
        false
    }

    pub fn resolve(&self, _fields: &Params) -> Result<Option<Json>, ScriptError> {
        Ok(None)
    }

    pub fn resolve_in(&self, _fields: &Params, _template: usize) -> Result<Option<Json>, ScriptError> {
        Ok(None)
    }

    pub fn describe_in(&self, _fields: &Params, _template: usize) -> Result<Option<String>, ScriptError> {
        Ok(None)
    }

    pub fn describe(&self, _params: &Params) -> Result<Option<String>, ScriptError> {
        Ok(None)
    }
}
