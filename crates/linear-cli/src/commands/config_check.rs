//! Offline checks use the same startup validation as normal commands.
use crate::config::{StartupConfig, render_retired_setting};
use crate::error::{Error, Result};
use crate::platform::output::{self, Stdout};

/// A hook's problems do not stop startup, since they stop only the writes
/// the hook is on; this check reports them, and notes about operations this
/// version does not know.
pub fn run(config: &StartupConfig, color: bool) -> Result<()> {
    for setting in &config.retired_settings {
        output::eprint(render_retired_setting(setting, color).as_bytes())?;
    }
    for note in &config.hooks.notes {
        output::eprint(format!("Note: {note}.\n").as_bytes())?;
    }
    if let Some(first) = config.hooks.problems.first() {
        let messages = config
            .hooks
            .problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(Error::new(messages).with_hint(first.hint.clone()));
    }
    let stdout = Stdout::new();
    stdout.write("✓ Configuration is valid.\n".as_bytes())?;
    stdout.flush()
}
