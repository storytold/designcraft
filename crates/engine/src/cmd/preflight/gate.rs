//! The `preflight` key of the commands that write output: check the document first, and warn about
//! its errors or refuse to go on. A command adds the key to its parameters and calls [`gate`]
//! before it writes anything.

use serde_json::Value;

use super::{counted, counts_text, full_check, resolved};
use crate::cmd::bad;
use crate::{EngineError, Result, Session};

/// What an output command does about preflight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gate {
    /// No check.
    #[default]
    Off,
    /// Write the output, with a warning that counts what was found.
    Warn,
    /// Refuse to write the output of a document with errors. Warnings don't stop it.
    Block,
}

impl Gate {
    /// The `preflight` key of `p`, the parameters of command `cmd`.
    pub fn read(cmd: &str, p: &Value) -> Result<Gate> {
        match p.get("preflight") {
            None | Some(Value::Null) => Ok(Gate::Off),
            Some(v) => match v.as_str() {
                Some("off") => Ok(Gate::Off),
                Some("warn") => Ok(Gate::Warn),
                Some("block") => Ok(Gate::Block),
                _ => Err(bad(cmd, "`preflight`: off, warn or block")),
            },
        }
    }

    /// What follows from a check with these counts: the warning of [`Gate::Warn`] when anything was
    /// found, the refusal of [`Gate::Block`] when there are errors.
    /// `profile` names the profile, or the profiles of a book's documents.
    pub fn settle(self, errors: usize, warnings: usize, profile: &str) -> Result<Option<String>> {
        match self {
            Gate::Warn if errors + warnings > 0 => Ok(Some(format!("Preflight: {} (profile {profile})", counts_text(errors, warnings)))),
            Gate::Block if errors > 0 => {
                let (found, them) = (counted(errors, "error"), if errors == 1 { "it" } else { "them" });
                Err(EngineError::Other(format!("Preflight found {found} (profile {profile}); fix {them}, or pass preflight \"warn\"")))
            }
            _ => Ok(None),
        }
    }
}

/// Does what `p`, the parameters of output command `cmd`, asks for with `preflight`: checks the
/// active document with its profile and the scope of the Preflight Options. Returns the warning
/// for the command's result, or the refusal.
pub(crate) fn gate(s: &mut Session, cmd: &str, p: &Value) -> Result<Option<String>> {
    let gate = Gate::read(cmd, p)?;
    if gate == Gate::Off {
        return Ok(None);
    }
    let used = resolved(s);
    let scope = s.prefs.preflight.scope();
    match full_check(s, &used.profile, scope) {
        Ok(issues) => {
            let (errors, warnings) = super::counts(&issues);
            gate.settle(errors, warnings, &used.name)
        }
        // A check that can't be made doesn't hold up output that was to be written anyway.
        Err(e) if gate == Gate::Warn => Ok(Some(format!("Preflight could not check the document: {e}"))),
        Err(e) => Err(e),
    }
}
