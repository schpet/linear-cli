//! The Secret Service keyring through libsecret's `secret-tool`.
use std::process::Output;

use super::process::{Tool, printed_key};
use super::{Keyring, LookupFailureCategory, LookupResult, Slot};
use crate::config::ConfigSecret;
use crate::error::Result;

/// For a missing `secret-tool`. Ubuntu ships libsecret without it.
const INSTALL: &str = "Install secret-tool (e.g. `apt install libsecret-tools` or `pacman -S libsecret`) to use the system keyring.";
const INSTALL_HINT: &str = "Install libsecret (e.g. `apt install libsecret-tools` or `pacman -S libsecret`), or set LINEAR_API_KEY.";

pub struct SecretTool {
    tool: Tool,
}

impl SecretTool {
    #[cfg(target_os = "linux")]
    pub fn new(overlay: crate::config::ChildEnvOverlay) -> Self {
        Self {
            tool: Tool::new("secret-tool", "secret-tool", overlay),
        }
    }

    #[cfg(test)]
    pub fn with_tool(tool: Tool) -> Self {
        Self { tool }
    }
}

fn attributes(slot: Slot, workspace: &str) -> [String; 4] {
    [
        "service".to_owned(),
        slot.service().to_owned(),
        "account".to_owned(),
        workspace.to_owned(),
    ]
}

fn arguments(action: &str, slot: Slot, workspace: &str) -> Vec<String> {
    std::iter::once(action.to_owned())
        .chain(attributes(slot, workspace))
        .collect()
}

/// Whether `secret-tool` found nothing to act on: it exits 1 without a
/// message when no item matches.
fn no_match(output: &Output) -> bool {
    output.status.code() == Some(1)
        && std::str::from_utf8(&output.stderr).is_ok_and(|stderr| stderr.trim().is_empty())
}

impl Keyring for SecretTool {
    fn get(&self, slot: Slot, workspace: &str) -> LookupResult {
        let output = match self.tool.run(&arguments("lookup", slot, workspace), None) {
            Ok(output) => output,
            Err(error) => return LookupResult::Failed(error.category()),
        };
        if output.status.success() {
            return printed_key(output.stdout);
        }
        if no_match(&output) {
            LookupResult::Miss
        } else {
            LookupResult::Failed(LookupFailureCategory::Other)
        }
    }

    /// The secret goes to stdin, never to the arguments, where other users
    /// could see it.
    fn set(&self, slot: Slot, workspace: &str, secret: &ConfigSecret) -> Result<()> {
        let args: Vec<String> = ["store".to_owned(), "--label".to_owned()]
            .into_iter()
            .chain([format!("{}: {workspace}", slot.service())])
            .chain(attributes(slot, workspace))
            .collect();
        let output = self
            .tool
            .run_change(&args, Some(secret.expose().as_bytes()), INSTALL_HINT)?;
        self.tool.check(&output, "store", &[0], Some(secret))
    }

    fn delete(&self, slot: Slot, workspace: &str) -> Result<()> {
        let output =
            self.tool
                .run_change(&arguments("clear", slot, workspace), None, INSTALL_HINT)?;
        // Nothing to clear: the entry is already gone, as asked.
        if no_match(&output) {
            return Ok(());
        }
        self.tool.check(&output, "clear", &[0], None)
    }

    /// Whether `secret-tool` runs at all; without arguments it only prints
    /// its usage.
    fn available(&self) -> bool {
        self.tool.run(&[], None).is_ok()
    }

    fn install_hint(&self) -> Option<&'static str> {
        Some(INSTALL)
    }
}
